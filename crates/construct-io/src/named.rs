//! Named views in use: the camera of one for a render, and the files for a picture of each.

use construct_model::views::NamedView;
use std::path::{Path, PathBuf};

/// The camera of a named view, as the app has it: half the height of the picture at the target is
/// distance · 12 / focal, whatever shape the picture is.
pub fn view_camera(v: &NamedView) -> construct_render::Camera {
    // straight up or down there is no way up: as near to it as the app's own views
    let (az, el) = (v.azimuth.to_radians(), v.elevation.clamp(-89.95, 89.95).to_radians());
    let dir = glam::DVec3::new(el.cos() * az.cos(), el.cos() * az.sin(), el.sin());
    let half = 12.0 / v.focal;
    construct_render::Camera {
        eye: (v.target + dir * v.distance).as_vec3(),
        target: v.target.as_vec3(),
        up: glam::Vec3::Z,
        fov_y: (2.0 * half.atan()) as f32,
        ortho_half_height: v.orthographic.then_some((v.distance * half) as f32),
    }
}

/// The view of that name, or which there are.
pub fn view_named<'a>(views: &'a [NamedView], name: &str) -> Result<&'a NamedView, String> {
    views.iter().find(|v| v.name.to_lowercase() == name.trim().to_lowercase()).ok_or_else(|| match views {
        [] => format!("no view '{name}': the design has no named views"),
        _ => format!("no view '{name}' ({})", views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", ")),
    })
}

/// A PNG in `dir` for each view, by its name as far as a file can have it, and each another.
pub fn view_files(views: &[NamedView], dir: &Path) -> Vec<PathBuf> {
    let mut taken = std::collections::HashSet::new();
    views
        .iter()
        .map(|v| {
            let clean: String = v.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(80).collect();
            let mut clean = clean.trim().to_string();
            // Windows keeps these for itself, with any ending
            let own = clean.to_uppercase();
            if ["CON", "PRN", "AUX", "NUL"].contains(&own.as_str()) || (own.len() == 4 && (own.starts_with("COM") || own.starts_with("LPT"))) {
                clean.push('_');
            }
            let name = (1..).map(|n| if n == 1 { clean.clone() } else { format!("{clean} {n}") }).find(|n| taken.insert(n.to_lowercase())).expect("some number is free");
            dir.join(name + ".png")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DVec3, Vec3};

    fn view(name: &str) -> NamedView {
        NamedView { name: name.into(), target: DVec3::new(1.0, 2.0, 3.0), azimuth: 90.0, elevation: 30.0, distance: 100.0, orthographic: false, focal: 50.0, shows: None }
    }

    #[test]
    fn a_render_from_a_named_view_has_its_camera() {
        // by hand: 86.6025 out along Y and 50 up; 12 / 50 of the distance is half the height
        let c = view_camera(&view("a"));
        assert!((c.eye - Vec3::new(1.0, 88.602_54, 53.0)).length() < 1e-4 && c.target == Vec3::new(1.0, 2.0, 3.0));
        assert!(((c.fov_y / 2.0).tan() - 0.24).abs() < 1e-6 && c.ortho_half_height.is_none());
        let c = view_camera(&NamedView { orthographic: true, ..view("a") });
        assert!((c.ortho_half_height.unwrap() - 24.0).abs() < 1e-5);
        // straight down is not quite, so that it has a way up
        let c = view_camera(&NamedView { elevation: 90.0, ..view("a") });
        assert!((c.eye - c.target).normalize().cross(Vec3::Z).length() > 1e-4);
    }

    /// What is in the middle of the view, and how large, in the picture itself: a box of 10 mm
    /// seen from the front, 24 mm high in the picture.
    #[test]
    fn the_picture_shows_what_the_view_does() {
        use construct_render::{Mesh, Scene, Settings};
        let quad = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|[x, z]: [f32; 2]| [x, 0.0, z]);
        let mesh = Mesh { positions: quad.to_vec(), indices: vec![0, 1, 2, 0, 2, 3], color: [0.8, 0.5, 0.2], finish: Default::default(), cover: None, layers: vec![], place: Default::default() };
        let v = NamedView { target: DVec3::new(5.0, 0.0, 5.0), azimuth: -90.0, elevation: 0.0, distance: 50.0, orthographic: true, ..view("a") };
        let st = Settings { width: 480, height: 240, samples: 1, ground: false, background: Some(Vec3::new(0.0, 0.0, 1.0)), ..Default::default() };
        let img = construct_render::render_scene(&Scene::new(&[mesh]), &view_camera(&v), &st, None);
        // 10 pixels to a mm, its middle at 240, 120
        let blue = |x: usize, y: usize| {
            let p = &img.rgba[(y * 480 + x) * 4..][..3];
            p[2] > 200 && p[0] < 60
        };
        for (x, y, out) in [(240, 120, false), (192, 72, false), (288, 168, false), (187, 120, true), (293, 120, true), (240, 67, true), (240, 173, true)] {
            assert_eq!(blue(x, y), out, "{x},{y}");
        }
    }

    #[test]
    fn each_view_has_a_file_of_its_own() {
        let all = ["Front: left/right", "front_ left_right", "con", "..", "Été 1", "COM1"].map(view);
        let got: Vec<String> = view_files(&all, Path::new("d")).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(got, ["Front_ left_right.png", "front_ left_right 2.png", "con_.png", "__.png", "Été 1.png", "COM1_.png"]);
        assert!(view_files(&all, Path::new("d")).iter().all(|p| p.parent() == Some(Path::new("d"))));
        assert_eq!(view_named(&all, " CON ").unwrap().name, "con");
        assert!(view_named(&all, "x").unwrap_err().contains("Été 1"));
    }
}
