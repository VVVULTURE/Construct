//! Named views: where the design was looked at from, kept with it to be gone back to.

use glam::DVec3;
use serde::{Deserialize, Deserializer, Serialize};
use std::ops::RangeInclusive;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedView {
    pub name: String,
    /// The point in the middle of the view, that it turns about, in mm.
    pub target: DVec3,
    /// Where the eye is, seen from there: degrees round Z from +X, and above the XY plane.
    pub azimuth: f64,
    pub elevation: f64,
    /// How far the eye is from the target, in mm. With the lens it is the zoom: half the height
    /// of the view at the target is distance · 12 / focal, in an orthographic view too.
    pub distance: f64,
    #[serde(default)]
    pub orthographic: bool,
    /// The focal length in mm on a 35 mm frame, 24 mm tall.
    pub focal: f64,
    /// The annotations it shows, by their numbers; none: all there are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shows: Option<Vec<u32>>,
}

impl NamedView {
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().any(char::is_control) {
            return Err("a view needs a name of one line".into());
        }
        let far = -1e9..=1e9;
        let all: [(&str, f64, RangeInclusive<f64>); 7] = [
            ("the target's X", self.target.x, far.clone()),
            ("the target's Y", self.target.y, far.clone()),
            ("the target's Z", self.target.z, far),
            ("the direction", self.azimuth, -360.0..=360.0),
            ("the height", self.elevation, -90.0..=90.0),
            ("the distance", self.distance, 1e-3..=1e7),
            ("the focal length", self.focal, 1.0..=2000.0),
        ];
        match all.into_iter().find(|(_, v, range)| !range.contains(v)) {
            Some((what, v, range)) => Err(format!("{}: {what} goes from {} to {}, not {v}", self.name.trim(), range.start(), range.end())),
            None => Ok(()),
        }
    }

    fn is_called(&self, name: &str) -> bool {
        self.name.trim().to_lowercase() == name.trim().to_lowercase()
    }
}

/// Each view can be gone to, and is the only one of its name.
pub fn check(all: &[NamedView]) -> Result<(), String> {
    for (i, v) in all.iter().enumerate() {
        v.check()?;
        if all[..i].iter().any(|b| b.is_called(&v.name)) {
            return Err(format!("there are two views called '{}'", v.name.trim()));
        }
    }
    Ok(())
}

/// The first of "View 1", "View 2" … that there is not.
pub fn free_name(all: &[NamedView]) -> String {
    (1..).map(|n| format!("View {n}")).find(|n| !all.iter().any(|v| v.is_called(n))).expect("there are more numbers than views")
}

/// From a file: views that cannot be gone to are left out, so that they do not keep the design
/// from opening.
pub(crate) fn from_file<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<NamedView>, D::Error> {
    let mut all: Vec<NamedView> = vec![];
    if let serde_json::Value::Array(list) = serde_json::Value::deserialize(d)? {
        for v in list.into_iter().filter_map(|v| serde_json::from_value::<NamedView>(v).ok()) {
            if v.check().is_ok() && !all.iter().any(|b| b.is_called(&v.name)) {
                all.push(v);
            }
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::command::{Command, History};

    fn view(name: &str) -> NamedView {
        NamedView { name: name.into(), target: DVec3::new(1.0, 2.0, 3.5), azimuth: -55.0, elevation: 30.0, distance: 123.25, orthographic: true, focal: 50.0, shows: None }
    }

    #[test]
    fn named_views_are_kept_checked_and_undone() {
        let mut doc = Document::new("v");
        let plain = doc.to_json();
        // nothing of them in a design without, which is one from before there were any
        assert!(!plain.contains("views"));
        let mut h = History::new();
        let set = |views: Vec<NamedView>| Command::SetNamedViews { views };
        h.apply(&mut doc, &set(vec![view(" Front left "), view("View 1")])).unwrap();
        assert_eq!(doc.named_views, [view("Front left"), view("View 1")]);
        assert_eq!(Document::from_json(&doc.to_json()).unwrap(), doc);
        assert_eq!(free_name(&doc.named_views), "View 2");
        for (bad, why) in [
            (vec![view("A"), view("a ")], "two views"),
            (vec![view(" ")], "name"),
            (vec![view("a\nb")], "name"),
            (vec![NamedView { target: DVec3::new(0.0, f64::NAN, 0.0), ..view("A") }], "target's Y"),
            (vec![NamedView { distance: 0.0, ..view("A") }], "distance"),
            (vec![NamedView { elevation: 91.0, ..view("A") }], "height"),
            (vec![NamedView { azimuth: f64::INFINITY, ..view("A") }], "direction"),
            (vec![NamedView { focal: 0.5, ..view("A") }], "focal"),
        ] {
            let e = h.apply(&mut doc, &set(bad)).unwrap_err().to_string();
            assert!(e.contains(why), "{e} without {why}");
        }
        assert_eq!(doc.named_views.len(), 2);
        h.undo(&mut doc);
        assert_eq!(doc.to_json(), plain);
    }

    #[test]
    fn damaged_views_do_not_keep_a_design_from_opening() {
        let read = |r: &str| {
            let text = Document::new("v").to_json();
            let at = text.rfind('}').unwrap();
            Document::from_json(&format!("{}, \"named_views\": {r} {}", &text[..at], &text[at..])).unwrap().named_views
        };
        let good = serde_json::to_string(&view("Good")).unwrap();
        let far = good.replace("123.25", "1e300").replace("Good", "Far");
        assert_eq!(read(&format!("[{far}, 7, {{\"name\": \"Half\"}}, {good}, null, {good}]")), [view("Good")]);
        for bad in ["7", "null", "{}", "\"x\""] {
            assert!(read(bad).is_empty(), "{bad}");
        }
    }
}
