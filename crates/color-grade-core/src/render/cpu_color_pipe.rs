use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use anyhow::Context;
use lru::LruCache;

use ocio_rs::transform::{
    BuiltinTransform, ColorSpaceTransform, FileTransform, GroupTransform, MatrixTransform,
    Transform,
};
use ocio_rs::{Config, ConfigIOProxy, StaticCPUProcessor, TransformDirection};

use color_grade_executor::ThreadPool;

use super::OutputColorSpace;
use super::cpu_kernel::{self, Lut129};

use crate::diagnostics::TraceEvent;
use crate::math::linalg;
use crate::media::{ColorProfile, MediaIcc};
use crate::settings::MonitorOutputTransform;

const INPUT_CACHE_CAPACITY: usize = 64;

pub struct CPUColorPipeline {
    input_processor_cache: Mutex<LruCache<u128, Arc<StaticCPUProcessor>>>,
    fallback_input_processor: Arc<StaticCPUProcessor>,
    camera_processor_cache: Mutex<LruCache<[[u32; 3]; 3], Arc<StaticCPUProcessor>>>,
    output_transform: Arc<StaticCPUProcessor>,
    output_lut: OnceLock<Arc<Lut129>>,
}

impl CPUColorPipeline {
    /// If someone still hold color pipe, return it;
    /// if not create a new one.
    /// This can reduce memory foot print when all project quit.
    pub fn shared(thread_pool: &ThreadPool) -> Arc<Self> {
        static PIPE: Mutex<Weak<CPUColorPipeline>> = Mutex::new(Weak::new());
        let mut slot = PIPE
            .lock()
            .expect("CPU color pipeline registry mutex poisoned");
        if let Some(pipeline) = slot.upgrade() {
            return pipeline;
        }
        let pipeline = Arc::new(Self::new());
        *slot = Arc::downgrade(&pipeline);
        let baking = pipeline.clone();
        // Touch output lut first time to bake lut async background
        thread_pool
            .spawn(async move {
                baking.output_lut();
            })
            .detach();
        pipeline
    }

    fn new() -> Self {
        let cfg =
            Config::from_file("ocio://cg-config-latest").expect("Load OCIO config should not fail");

        // Images without an ICC profile are interpreted as display-referred sRGB
        // sRGB - Display -> CIE XYZ_D65 - Display
        //                -> (see as) CIE-XYZ-D65 - SDR-100nit-P3-D65_2.0
        //                -> ACES2065-1
        //                -> ACEScct
        let fallback_input_processor = {
            let group = GroupTransform::create().expect("create display input group");

            let to_xyz = ColorSpaceTransform::create().expect("create display color transform");
            to_xyz
                .set_src("sRGB - Display")
                .expect("set display source");
            to_xyz
                .set_dst("CIE XYZ-D65 - Display-referred")
                .expect("set display-reference XYZ destination");
            group
                .append_transform(&to_xyz)
                .expect("append display color transform");

            let inverse_view = BuiltinTransform::create().expect("create inverse view transform");
            inverse_view
                .set_style("ACES-OUTPUT - ACES2065-1_to_CIE-XYZ-D65 - SDR-100nit-P3-D65_2.0")
                .expect("set inverse view style");
            inverse_view
                .try_set_direction(TransformDirection::Inverse)
                .expect("set inverse view direction");
            group
                .append_transform(&inverse_view)
                .expect("append inverse view transform");

            let to_cct = ColorSpaceTransform::create().expect("create ACEScct transform");
            to_cct.set_src("ACES2065-1").expect("set ACES2065-1 source");
            to_cct.set_dst("ACEScct").expect("set ACEScct destination");
            group
                .append_transform(&to_cct)
                .expect("append ACEScct transform");

            cfg.processor_from_transform(&Transform::Group(group), TransformDirection::Forward)
                .expect("create display-to-ACEScct processor")
                .default_cpu_processor()
                .expect("allocate display-to-ACEScct processor")
                .try_into_static()
                .expect("display-to-ACEScct processor must be static")
        };

        // ACEScct -> Display P3
        let output_transform = cfg
            .processor_display(
                "ACEScct",
                // Keep this in sync with the main window's `use_display_p3`
                // setting.
                "Display P3 - Display",
                "ACES 2.0 - SDR 100 nits (P3 D65)",
                TransformDirection::Forward,
            )
            .expect("Create display processor should not fail")
            .default_cpu_processor()
            .expect("Allocate CPU processor should not fail")
            .try_into_static()
            .expect("Processor should not contain dynamic properties");

        Self {
            input_processor_cache: Mutex::new(LruCache::new(
                NonZeroUsize::new(INPUT_CACHE_CAPACITY).unwrap(),
            )),
            fallback_input_processor: Arc::new(fallback_input_processor),
            camera_processor_cache: Mutex::new(LruCache::new(
                NonZeroUsize::new(INPUT_CACHE_CAPACITY).unwrap(),
            )),
            output_transform: Arc::new(output_transform),
            output_lut: OnceLock::new(),
        }
    }

    fn input_processor_from_icc(&self, icc: &MediaIcc) -> anyhow::Result<Arc<StaticCPUProcessor>> {
        let key = icc.hash();
        if let Some(processor) = self
            .input_processor_cache
            .lock()
            .expect("Input processor cache mutex poisoned")
            .get(&key)
            .cloned()
        {
            return Ok(processor);
        }

        // Add a file proxy to bypass OCIO requiring a icc file on disk
        let path = format!("/not/exists/icc-{key}.icc");

        let proxy = ConfigIOProxy::create().expect("Create Config Proxy should not fail");
        let success = proxy
            .set_lut_data_with_hash_bytes(&path, icc.raw(), &key.to_le_bytes())
            .expect("Insert lut data should not fail");
        assert!(success, "Proxy should accept lut data");

        // Create processor
        let config =
            Config::from_file("ocio://cg-config-latest").expect("Load OCIO config should not fail");
        config
            .set_config_io_proxy_object(&proxy)
            .expect("Insert proxy should not fail");
        let group = GroupTransform::create().expect("Create group transform should not fail");

        // ICC -> CIE XYZ-D65
        let file = FileTransform::create().expect("Create file transform should not failed");
        file.set_src(&path).expect("Set source should not fail");
        file.set_direction(TransformDirection::Inverse);
        group
            .append_transform(&file)
            .expect("Append file transform should not fail");

        if icc.is_display_referred() {
            // CIE XYZ-D65 (see as Display Referred)
            //      -> ACES2065-1
            //      -> ACEScct
            let inverse_view = BuiltinTransform::create().expect("create inverse view transform");
            inverse_view
                .set_style("ACES-OUTPUT - ACES2065-1_to_CIE-XYZ-D65 - SDR-100nit-P3-D65_2.0")
                .expect("set inverse view style");
            inverse_view
                .try_set_direction(TransformDirection::Inverse)
                .expect("set inverse view direction");
            group
                .append_transform(&inverse_view)
                .expect("append inverse view transform");

            let to_cct = ColorSpaceTransform::create().expect("create ACEScct transform");
            to_cct.set_src("ACES2065-1").expect("set ACES2065-1 source");
            to_cct.set_dst("ACEScct").expect("set ACEScct destination");
            group
                .append_transform(&to_cct)
                .expect("append ACEScct transform");
        } else {
            // CIE XYZ-D65 (see as Scene Referred)
            //      -> ACEScct
            let to_cct = ColorSpaceTransform::create().expect("create scene color transform");
            to_cct
                .set_src("CIE XYZ-D65 - Scene-referred")
                .expect("set scene source");
            to_cct.set_dst("ACEScct").expect("set ACEScct destination");
            group
                .append_transform(&to_cct)
                .expect("append scene color transform");
        }

        let processor = config
            .processor_from_transform(&Transform::Group(group), TransformDirection::Forward)
            .context("Failed to create processor from icc")?;
        let cpu = Arc::new(
            processor
                .default_cpu_processor()
                .expect("Allocate CPU processor should not failed")
                .try_into_static()
                .expect("CPU processor should not contain dynamic properties"),
        );
        {
            let mut cache = self
                .input_processor_cache
                .lock()
                .expect("Input processor cache mutex poisoned");
            // A concurrent miss may have published the same key while we built it.
            if let Some(existing) = cache.get(&key) {
                return Ok(existing.clone());
            }
            cache.push(key, cpu.clone());
        };
        Ok(cpu)
    }

    fn input_processor_from_camera_matrix(
        &self,
        matrix: linalg::Mat3F,
    ) -> anyhow::Result<Arc<StaticCPUProcessor>> {
        // Use matrix itself as hash key
        let key = matrix.map(|row| row.map(f32::to_bits));
        if let Some(processor) = self
            .camera_processor_cache
            .lock()
            .expect("Input processor cache mutex poisoned")
            .get(&key)
            .cloned()
        {
            return Ok(processor);
        }

        let config =
            Config::from_file("ocio://cg-config-latest").expect("Load OCIO config should not fail");
        let group = GroupTransform::create().expect("Create group transform should not fail");

        // camera RGB -> linear Rec.709 (sRGB)
        let matrix_transform =
            MatrixTransform::create().expect("Create matrix transform should not fail");
        let mat4 = linalg::mat3f_to_mat4(&matrix);
        matrix_transform
            .set_matrix(&mat4)
            .expect("Set matrix should not fail");
        group
            .append_transform(&matrix_transform)
            .expect("Append matrix transform should not fail");

        // scene-linear Rec.709 -> ACEScct
        let to_cct = ColorSpaceTransform::create().expect("create ACEScct transform");
        to_cct
            .set_src("Linear Rec.709 (sRGB)")
            .expect("set source should not fail");
        to_cct
            .set_dst("ACEScct")
            .expect("set destination should not fail");
        group
            .append_transform(&to_cct)
            .expect("append ACEScct transform should not fail");

        let processor = config
            .processor_from_transform(&Transform::Group(group), TransformDirection::Forward)
            .context("Failed to create processor from camera matrix")?;
        let cpu = Arc::new(
            processor
                .default_cpu_processor()
                .expect("Allocate CPU processor should not failed")
                .try_into_static()
                .expect("CPU processor should not contain dynamic properties"),
        );
        {
            let mut cache = self
                .camera_processor_cache
                .lock()
                .expect("Input processor cache mutex poisoned");
            // A concurrent miss may have published the same key while we built it.
            if let Some(existing) = cache.get(&key) {
                return Ok(existing.clone());
            }
            cache.push(key, cpu.clone());
        }
        Ok(cpu)
    }

    pub fn srgb_to_acescct(&self, color: &mut [f32; 4]) {
        self.fallback_input_processor.apply_rgba(color);
    }

    pub(super) fn apply(rgba: &mut [f32], processor: &StaticCPUProcessor) {
        processor.apply_rgba_pixels(rgba, (rgba.len() / 4) as i64, 4);
    }

    pub(super) fn get_input(&self, profile: &ColorProfile) -> Arc<StaticCPUProcessor> {
        match profile {
            ColorProfile::Camera { to_linear_srgb } => self
                .input_processor_from_camera_matrix(*to_linear_srgb)
                .unwrap_or_else(|e| {
                    error!("{e:#}");
                    self.fallback_input_processor.clone()
                }),
            ColorProfile::Icc(icc) => self.input_processor_from_icc(icc).unwrap_or_else(|e| {
                error!("{e:#}");
                self.fallback_input_processor.clone()
            }),
            ColorProfile::Srgb => self.fallback_input_processor.clone(),
        }
    }

    fn output_lut(&self) -> &Arc<Lut129> {
        self.output_lut.get_or_init(|| {
            let mut event = TraceEvent::new("Bake output LUT");
            let lut = Arc::new(
                Lut129::new(-0.125..=1.125, |rgb| {
                    let pixels = rgb.len() as i64;
                    self.output_transform
                        .try_apply_rgb_pixels(rgb.as_flattened_mut(), pixels, 3)
                        .context("Failed to bake CPU output LUT")
                })
                .unwrap(),
            );
            event.mark("Bake 129^3 LUT");
            event.print();
            lut
        })
    }

    pub(super) fn select_output(
        &self,
        output_color_space: OutputColorSpace,
        monitor_output_transform: MonitorOutputTransform,
    ) -> CPUOutputTransform {
        if output_color_space == OutputColorSpace::ACEScct {
            return CPUOutputTransform::Bypass;
        }
        if monitor_output_transform == MonitorOutputTransform::Lut129 {
            return CPUOutputTransform::Lut {
                lut: self.output_lut().clone(),
            };
        }
        CPUOutputTransform::Exact(self.output_transform.clone())
    }
}

pub(super) enum CPUOutputTransform {
    Bypass,
    Exact(Arc<StaticCPUProcessor>),
    Lut { lut: Arc<Lut129> },
}

impl CPUOutputTransform {
    pub(super) fn apply(&self, rgba: &mut [f32]) {
        match self {
            Self::Bypass => {}
            Self::Exact(processor) => CPUColorPipeline::apply(rgba, processor),
            Self::Lut { lut } => cpu_kernel::apply_lut(rgba, lut),
        }
    }

    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Bypass => "bypass",
            Self::Exact(_) => "exact",
            Self::Lut { .. } => "lut129",
        }
    }
}
