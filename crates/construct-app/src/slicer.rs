//! Handing a print to a slicer installed on this computer: finding the usual ones, and opening
//! an exported file in the one chosen.

use std::path::{Path, PathBuf};

/// Install folder (or the start of its name), program, and the name to show.
#[cfg(windows)]
const KNOWN: &[(&str, &str, &str)] = &[
    ("OrcaSlicer", "orca-slicer.exe", "OrcaSlicer"),
    ("Bambu Studio", "bambu-studio.exe", "Bambu Studio"),
    ("Prusa3D/PrusaSlicer", "prusa-slicer.exe", "PrusaSlicer"),
    ("SuperSlicer", "superslicer.exe", "SuperSlicer"),
    ("UltiMaker Cura", "UltiMaker-Cura.exe", "Cura"),
    ("Ultimaker Cura", "Ultimaker-Cura.exe", "Cura"),
    ("Creality/Creality Print", "CrealityPrint.exe", "Creality Print"),
];
#[cfg(not(windows))]
const KNOWN: &[(&str, &str, &str)] = &[
    ("", "orca-slicer", "OrcaSlicer"),
    ("", "bambu-studio", "Bambu Studio"),
    ("", "prusa-slicer", "PrusaSlicer"),
    ("", "superslicer", "SuperSlicer"),
    ("", "cura", "Cura"),
    ("OrcaSlicer.app/Contents/MacOS", "OrcaSlicer", "OrcaSlicer"),
    ("BambuStudio.app/Contents/MacOS", "BambuStudio", "Bambu Studio"),
    ("PrusaSlicer.app/Contents/MacOS", "PrusaSlicer", "PrusaSlicer"),
    ("UltiMaker Cura.app/Contents/MacOS", "UltiMaker-Cura", "Cura"),
];

fn roots() -> Vec<PathBuf> {
    if cfg!(windows) {
        let mut v: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|k| std::env::var_os(k)).map(PathBuf::from).collect();
        v.extend(std::env::var_os("LOCALAPPDATA").map(|p| Path::new(&p).join("Programs")));
        v
    } else {
        ["/usr/bin", "/usr/local/bin", "/Applications"].map(PathBuf::from).to_vec()
    }
}

/// The name of a usual one, by its program.
pub fn name_of(program: &Path) -> Option<String> {
    let file = program.file_name()?.to_string_lossy().to_lowercase();
    KNOWN.iter().find(|k| k.1.to_lowercase() == file).map(|k| k.2.to_string())
}

/// The slicers installed here, as name and program.
pub fn installed() -> Vec<(String, PathBuf)> {
    find_in(&roots())
}

fn find_in(roots: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for (folder, program, name) in KNOWN {
        for root in roots {
            // folders that start with the name too: Cura's carries its version
            let full = root.join(folder);
            let start = full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut dirs = vec![full.clone()];
            if !folder.is_empty()
                && let Some(read) = full.parent().and_then(|p| std::fs::read_dir(p).ok())
            {
                let mut more: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&start)) && *p != full).collect();
                more.sort();
                // the newest version first
                dirs.extend(more.into_iter().rev());
            }
            if let Some(exe) = dirs.into_iter().map(|d| d.join(program)).find(|p| p.is_file())
                && !out.iter().any(|o| o.0 == *name)
            {
                out.push((name.to_string(), exe));
            }
        }
    }
    out
}

/// A new file for a print of `design` in the temporary folder; an earlier print a slicer may
/// still have open is left alone.
pub fn print_file(design: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("Construct prints");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let clean: String = design.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(80).collect();
    let clean = if clean.trim().is_empty() { "design" } else { clean.trim() };
    Ok((1..).map(|n| dir.join(if n == 1 { format!("{clean}.3mf") } else { format!("{clean} {n}.3mf") })).find(|p| !p.exists()).expect("some number is free"))
}

/// Starts `program` with `file` as its only argument, and does not wait for it.
pub fn open(program: &Path, file: &Path) -> Result<(), String> {
    let mut c = std::process::Command::new(program);
    c.arg(file);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // no console window flashes up for programs that would bring one
        c.creation_flags(0x0800_0000);
    }
    c.spawn().map(|_| ()).map_err(|e| format!("{} did not start: {e}", program.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("construct-slicer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(windows)]
    #[test]
    fn finds_slicers_and_the_newest_of_several_versions() {
        let d = folder("find");
        assert!(find_in(std::slice::from_ref(&d)).is_empty());
        for p in ["OrcaSlicer/orca-slicer.exe", "UltiMaker Cura 5.6.0/UltiMaker-Cura.exe", "UltiMaker Cura 5.8.1/UltiMaker-Cura.exe", "Prusa3D/PrusaSlicer/prusa-slicer.exe", "Bambu Studio/readme.txt"] {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        }
        let f = find_in(std::slice::from_ref(&d));
        assert_eq!(f.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["OrcaSlicer", "PrusaSlicer", "Cura"]);
        assert!(f[2].1.to_string_lossy().contains("5.8.1"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn print_files_have_safe_names_and_never_replace_one() {
        let name = format!("../a:b {}", std::process::id());
        let a = print_file(&name).unwrap();
        assert_eq!(a.parent().unwrap(), std::env::temp_dir().join("Construct prints"));
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("___a_b "));
        std::fs::write(&a, b"x").unwrap();
        let b = print_file(&name).unwrap();
        assert!(b != a && !b.exists());
        std::fs::remove_file(a).unwrap();
        assert!(print_file("").unwrap().file_name().unwrap().to_string_lossy().starts_with("design"));
    }

    /// A stand-in slicer writes down what it was given.
    #[test]
    fn the_program_gets_the_file() {
        let d = folder("open");
        let file = d.join("my part.3mf");
        std::fs::write(&file, b"3mf").unwrap();
        let seen = d.join("seen.txt");
        #[cfg(windows)]
        let program = {
            let p = d.join("fake.cmd");
            std::fs::write(&p, "@echo %~1> \"%~dp0seen.tmp\"\r\n@move \"%~dp0seen.tmp\" \"%~dp0seen.txt\" >nul\r\n").unwrap();
            p
        };
        #[cfg(not(windows))]
        let program = {
            use std::os::unix::fs::PermissionsExt;
            let p = d.join("fake.sh");
            std::fs::write(&p, "#!/bin/sh\nd=$(dirname \"$0\")\necho \"$1\" > \"$d/seen.tmp\"\nmv \"$d/seen.tmp\" \"$d/seen.txt\"\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        open(&program, &file).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !seen.exists() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&seen).unwrap().trim(), file.to_string_lossy());
        assert!(open(&d.join("missing.exe"), &file).unwrap_err().contains("did not start"));
    }
}
