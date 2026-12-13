use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use cc::compile_commands::{CompileCommandCollector, json_compilation_database};

/// The source list mirrors `Makefile.am`'s `lib_libraw_a_SOURCES` from LibRaw.
const SOURCES: &[&str] = &[
    "src/libraw_c_api.cpp",
    "src/libraw_datastream.cpp",
    "src/decoders/canon_600.cpp",
    "src/decoders/crx.cpp",
    "src/decoders/pana8.cpp",
    "src/decoders/decoders_dcraw.cpp",
    "src/decoders/sonycc.cpp",
    "src/decompressors/losslessjpeg.cpp",
    "src/decoders/decoders_libraw_dcrdefs.cpp",
    "src/decoders/olympus14.cpp",
    "src/decoders/decoders_libraw.cpp",
    "src/decoders/dng.cpp",
    "src/decoders/fp_dng.cpp",
    "src/decoders/fuji_compressed.cpp",
    "src/decoders/generic.cpp",
    "src/decoders/kodak_decoders.cpp",
    "src/decoders/load_mfbacks.cpp",
    "src/decoders/smal.cpp",
    "src/decoders/unpack_thumb.cpp",
    "src/decoders/unpack.cpp",
    "src/demosaic/aahd_demosaic.cpp",
    "src/demosaic/ahd_demosaic.cpp",
    "src/demosaic/dcb_demosaic.cpp",
    "src/demosaic/dht_demosaic.cpp",
    "src/demosaic/misc_demosaic.cpp",
    "src/demosaic/xtrans_demosaic.cpp",
    "src/integration/dngsdk_glue.cpp",
    "src/integration/rawspeed_glue.cpp",
    "src/metadata/adobepano.cpp",
    "src/metadata/canon.cpp",
    "src/metadata/ciff.cpp",
    "src/metadata/cr3_parser.cpp",
    "src/metadata/epson.cpp",
    "src/metadata/exif_gps.cpp",
    "src/metadata/fuji.cpp",
    "src/metadata/identify_tools.cpp",
    "src/metadata/identify.cpp",
    "src/metadata/kodak.cpp",
    "src/metadata/leica.cpp",
    "src/metadata/makernotes.cpp",
    "src/metadata/mediumformat.cpp",
    "src/metadata/minolta.cpp",
    "src/metadata/misc_parsers.cpp",
    "src/metadata/nikon.cpp",
    "src/metadata/normalize_model.cpp",
    "src/metadata/olympus.cpp",
    "src/metadata/hasselblad_model.cpp",
    "src/metadata/p1.cpp",
    "src/metadata/pentax.cpp",
    "src/metadata/samsung.cpp",
    "src/metadata/sony.cpp",
    "src/metadata/tiff.cpp",
    "src/postprocessing/aspect_ratio.cpp",
    "src/postprocessing/dcraw_process.cpp",
    "src/postprocessing/mem_image.cpp",
    "src/postprocessing/postprocessing_aux.cpp",
    "src/postprocessing/postprocessing_utils_dcrdefs.cpp",
    "src/postprocessing/postprocessing_utils.cpp",
    "src/preprocessing/ext_preprocess.cpp",
    "src/preprocessing/raw2image.cpp",
    "src/preprocessing/subtract_black.cpp",
    "src/tables/cameralist.cpp",
    "src/tables/colorconst.cpp",
    "src/tables/colordata.cpp",
    "src/tables/wblists.cpp",
    "src/utils/curves.cpp",
    "src/utils/decoder_info.cpp",
    "src/utils/init_close_utils.cpp",
    "src/utils/open.cpp",
    "src/utils/phaseone_processing.cpp",
    "src/utils/read_utils.cpp",
    "src/utils/thumb_utils.cpp",
    "src/utils/utils_dcraw.cpp",
    "src/utils/utils_libraw.cpp",
    "src/write/apply_profile.cpp",
    "src/write/file_write.cpp",
    "src/write/tiff_writer.cpp",
    "src/x3f/x3f_parse_process.cpp",
    "src/x3f/x3f_utils_patched.cpp",
];

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let libraw_dir = manifest_dir.join("../../third_party/LibRaw");
    let header = libraw_dir.join("libraw/libraw.h");
    assert!(
        header.exists(),
        "LibRaw sources are missing at {}. Run `git submodule update --init --recursive`.",
        libraw_dir.display()
    );

    let libraw_dir = libraw_dir.canonicalize().unwrap_or(libraw_dir);

    // `std::fs::canonicalize` returns a `\\?\` verbatim path on Windows,
    // which MSVC's cl.exe cannot open. Strip the prefix so the compiler
    // can find the sources.
    #[cfg(windows)]
    let libraw_dir = {
        let path = libraw_dir.to_string_lossy().into_owned();
        match path.strip_prefix(r"\\?\") {
            Some(stripped) => PathBuf::from(stripped),
            None => libraw_dir,
        }
    };

    println!("cargo:rerun-if-changed=src/shim.cpp");
    println!("cargo:rerun-if-changed={}", libraw_dir.display());

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let (collector, commands) = CompileCommandCollector::new();
    let collector = Arc::new(collector);

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .include(&libraw_dir)
        .file(manifest_dir.join("src/shim.cpp"))
        .files(SOURCES.iter().map(|source| libraw_dir.join(source)))
        .message_logger(Some(collector))
        .warnings(false);

    if target_os == "windows" {
        // Mirrors Makefile.msvc's static library configuration.
        build
            .define("LIBRAW_NODLL", None)
            .define("LIBRAW_BUILDLIB", None)
            .define("WIN32", None)
            .define("_CRT_SECURE_NO_WARNINGS", None)
            .define("_ENABLE_EXTENDED_ALIGNED_STORAGE", None)
            .flag_if_supported("/EHsc");
        println!("cargo:rustc-link-lib=ws2_32");
    } else {
        build.flag("-pthread");
    }

    build.compile("libraw");

    let database = json_compilation_database(commands).to_string();
    if let Err(e) = fs::write(manifest_dir.join("compile_commands.json"), database) {
        println!(
            "cargo:warning=failed to write a compile_commands.json for LibRaw: {e}. \
             You can still build; only IDE indexing is affected."
        );
    }
}
