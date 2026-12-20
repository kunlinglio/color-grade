//! Copy the compile database that ocio-sys' bundled CMake build generates to
//! the repo root as `compile_commands.json`, so clangd / clice can index the
//! OpenColorIO C++ sources.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=Cargo.lock");

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let dest = manifest_dir.join("compile_commands.json");
    let db = match newest_compile_database() {
        Ok(Some(db)) => db,
        Ok(None) => {
            println!(
                "cargo:warning=no bundled OCIO compile_commands.json found; the repo-root copy was not updated. Ensure you have updated the submodules and the compilation of ocio-sys succeeded"
            );
            return;
        }
        Err(error) => {
            println!("cargo:warning=failed to find the OCIO compile database: {error}");
            return;
        }
    };

    println!("cargo:rerun-if-changed={}", db.display());

    if let Err(error) = sync_copy(&db, &dest) {
        println!(
            "cargo:warning=failed to copy the OCIO compile database to {}: {error}. \
             You can still build; only IDE indexing is affected.",
            dest.display()
        );
    }
}

/// Find the compile database that ocio-sys' bundled CMake build generated.
/// The build lives in different places per platform:
///   - Windows:    `%TEMP%/ocrs/<hash>/cmake-<generator>/build`
///     (ocio-sys 0.4.0 relocates it here to dodge Windows' path-length limit)
///   - macOS/Linux: `target/<profile>/build/ocio-sys/<hash>/out/cmake-<generator>/build`
///     (legacy Cargo: `target/<profile>/build/ocio-sys-<hash>/out/cmake-<generator>/build`)
fn newest_compile_database() -> std::io::Result<Option<PathBuf>> {
    let mut newest: Option<(SystemTime, PathBuf)> = None;

    // Windows location: `%TEMP%/ocrs/<hash>/cmake-*/build/compile_commands.json`.
    let temp_root = env::temp_dir().join("ocrs");
    if let Ok(hash_dirs) = fs::read_dir(&temp_root) {
        for hash_dir in hash_dirs {
            let hash_dir = hash_dir?;
            if !hash_dir.path().is_dir() {
                continue;
            }
            for gen_dir in fs::read_dir(hash_dir.path())? {
                let gen_dir = gen_dir?;
                if gen_dir.file_name().to_string_lossy().starts_with("cmake-") {
                    consider(
                        &mut newest,
                        gen_dir.path().join("build").join("compile_commands.json"),
                    )?;
                }
            }
        }
    }

    // macOS/Linux (and older ocio-sys): the build lives under OUT_DIR's Cargo
    // build directory (`target/<profile>/build`).
    let out_dir = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| std::io::Error::other("OUT_DIR is not set"))?,
    );
    let build_root = out_dir
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == "build"))
        .ok_or_else(|| std::io::Error::other("OUT_DIR has no Cargo build directory"))?;

    // Cargo layouts:
    //   - modern: `build/ocio-sys/<hash>/out/cmake-*/build/compile_commands.json`
    //   - legacy: `build/ocio-sys-<hash>/out/cmake-*/build/compile_commands.json`
    let mut out_dirs = Vec::new();
    if let Ok(entries) = fs::read_dir(build_root) {
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == "ocio-sys" {
                let hash_dirs = match fs::read_dir(entry.path()) {
                    Ok(hash_dirs) => hash_dirs,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error),
                };
                for hash_dir in hash_dirs {
                    let hash_dir = hash_dir?;
                    // Stray files (e.g. .DS_Store) can end up in the build directory.
                    if hash_dir.path().is_dir() {
                        out_dirs.push(hash_dir.path().join("out"));
                    }
                }
            } else if name.starts_with("ocio-sys-") {
                out_dirs.push(entry.path().join("out"));
            }
        }
    }
    for out in out_dirs {
        if !out.is_dir() {
            continue;
        }
        let files = match fs::read_dir(&out) {
            Ok(files) => files,
            // Cargo also creates ocio-sys directories for the build-script
            // executable; those have no out directory.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for file in files {
            let file = file?;
            if file.file_name().to_string_lossy().starts_with("cmake-") {
                consider(
                    &mut newest,
                    file.path().join("build").join("compile_commands.json"),
                )?;
            }
        }
    }

    Ok(newest.map(|(_, db)| db))
}

/// Track `db` as the newest candidate if it exists and is newer than the current one.
fn consider(newest: &mut Option<(SystemTime, PathBuf)>, db: PathBuf) -> std::io::Result<()> {
    let metadata = match fs::metadata(&db) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() {
        return Ok(());
    }
    let modified = metadata.modified()?;
    if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
        *newest = Some((modified, db));
    }
    Ok(())
}

fn sync_copy(source: &Path, dest: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_symlink() => fs::remove_file(dest)?,
        Ok(meta) if meta.is_file() => {
            if fs::read(source)? == fs::read(dest)? {
                return Ok(());
            }
        }
        Ok(_) => {
            return Err(io::Error::other(format!(
                "{} exists and is not a regular file",
                dest.display()
            )));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::copy(source, dest).map(|_| ())
}
