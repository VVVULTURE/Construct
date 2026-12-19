//! Appearances: how a body looks, apart from what it is made of. No image files: textures are
//! worked out on the surface.

use serde::{Deserialize, Serialize};

/// How a surface takes light, each from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    /// 0 paint and plastic, 1 bare metal, whose reflections take its colour.
    pub metal: f32,
    /// 0 a mirror, 1 fully matt.
    pub roughness: f32,
    /// How much light passes through: 0 for solid colours.
    #[serde(default)]
    pub clear: f32,
}

/// A whole appearance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// sRGB, 0 to 1.
    pub rgb: [f32; 3],
    #[serde(flatten)]
    pub surface: Surface,
    /// One of `TEXTURES`.
    #[serde(default = "plain")]
    pub texture: String,
}

fn plain() -> String {
    "None".into()
}

impl Look {
    pub fn check(&self) -> Result<(), String> {
        let s = &self.surface;
        if !self.rgb.iter().chain([&s.metal, &s.roughness, &s.clear]).all(|v| (0.0..=1.0).contains(v)) {
            return Err("an appearance's colour, metal, roughness and clear go from 0 to 1".into());
        }
        if !crate::TEXTURES.contains(&self.texture.as_str()) {
            return Err(format!("unknown texture '{}' ({})", self.texture, crate::TEXTURES.join(", ")));
        }
        Ok(())
    }
}

/// An appearance with a name; the user's own are kept like this too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    pub look: Look,
}

type Row = (&'static str, u32, f32, f32, f32, &'static str);

/// Group, then name, colour, metal, roughness, clear and texture.
const LIBRARY: &[(&str, &[Row])] = &[
    ("Metal", &[
        ("Chrome", 0xd8dadd, 1.0, 0.03, 0.0, "None"),
        ("Polished steel", 0xa8abae, 1.0, 0.1, 0.0, "None"),
        ("Satin steel", 0x96999c, 1.0, 0.35, 0.0, "None"),
        ("Brushed steel", 0xa8a8ab, 1.0, 0.2, 0.0, "Brushed"),
        ("Brushed aluminium", 0xd1d4d9, 1.0, 0.25, 0.0, "Brushed"),
        ("Gold", 0xffd27a, 1.0, 0.12, 0.0, "None"),
        ("Polished brass", 0xe0b861, 1.0, 0.12, 0.0, "None"),
        ("Copper", 0xed9470, 1.0, 0.15, 0.0, "None"),
        ("Bronze", 0xa8784c, 1.0, 0.3, 0.0, "None"),
        ("Cast iron", 0x59595c, 1.0, 0.6, 0.0, "None"),
    ]),
    ("Anodised", &[
        ("Anodised black", 0x2c2d30, 1.0, 0.35, 0.0, "None"),
        ("Anodised red", 0xc22d2d, 1.0, 0.3, 0.0, "None"),
        ("Anodised orange", 0xe0742a, 1.0, 0.3, 0.0, "None"),
        ("Anodised green", 0x3f9f5c, 1.0, 0.3, 0.0, "None"),
        ("Anodised blue", 0x2f6fd0, 1.0, 0.3, 0.0, "None"),
        ("Anodised purple", 0x7a48c0, 1.0, 0.3, 0.0, "None"),
    ]),
    ("Paint, gloss", &[
        ("Gloss white", 0xf0f0ee, 0.0, 0.08, 0.0, "None"),
        ("Gloss black", 0x17181a, 0.0, 0.06, 0.0, "None"),
        ("Gloss red", 0xb81d1d, 0.0, 0.08, 0.0, "None"),
        ("Gloss orange", 0xe66a12, 0.0, 0.08, 0.0, "None"),
        ("Gloss yellow", 0xf0c010, 0.0, 0.08, 0.0, "None"),
        ("Gloss green", 0x22803a, 0.0, 0.08, 0.0, "None"),
        ("Gloss blue", 0x1a4fa8, 0.0, 0.08, 0.0, "None"),
    ]),
    ("Plastic and powder coat", &[
        ("Matt white", 0xe6e6e3, 0.0, 0.6, 0.0, "None"),
        ("Matt light grey", 0xb4b7ba, 0.0, 0.6, 0.0, "None"),
        ("Matt dark grey", 0x4a4d52, 0.0, 0.6, 0.0, "None"),
        ("Matt black", 0x202124, 0.0, 0.65, 0.0, "None"),
        ("Matt red", 0xb03030, 0.0, 0.6, 0.0, "None"),
        ("Matt orange", 0xe07a2c, 0.0, 0.6, 0.0, "None"),
        ("Matt yellow", 0xe6c23a, 0.0, 0.6, 0.0, "None"),
        ("Matt green", 0x3f8f52, 0.0, 0.6, 0.0, "None"),
        ("Matt blue", 0x2f62ad, 0.0, 0.6, 0.0, "None"),
        ("Black rubber", 0x1f1f21, 0.0, 0.9, 0.0, "None"),
    ]),
    ("Clear", &[
        ("Clear glass", 0xe4f4f0, 0.0, 0.02, 0.9, "None"),
        ("Green glass", 0x5fb58a, 0.0, 0.02, 0.8, "None"),
        ("Smoked acrylic", 0x55585c, 0.0, 0.04, 0.6, "None"),
        ("Clear red", 0xd83434, 0.0, 0.04, 0.75, "None"),
        ("Clear amber", 0xf0a020, 0.0, 0.04, 0.75, "None"),
        ("Clear blue", 0x3a78e0, 0.0, 0.04, 0.75, "None"),
    ]),
    ("Wood, carbon and stone", &[
        ("Pine", 0xd8b27c, 0.0, 0.7, 0.0, "Wood"),
        ("Oak finish", 0x9a7650, 0.0, 0.65, 0.0, "Wood"),
        ("Cherry", 0x9a5534, 0.0, 0.5, 0.0, "Wood"),
        ("Walnut", 0x5e4330, 0.0, 0.6, 0.0, "Wood"),
        ("Lacquered walnut", 0x5e4330, 0.0, 0.12, 0.0, "Wood"),
        ("Carbon fibre, gloss", 0x28292b, 0.0, 0.1, 0.0, "Carbon fibre"),
        ("Carbon fibre, matt", 0x28292b, 0.0, 0.5, 0.0, "Carbon fibre"),
        ("Concrete finish", 0x9e9c94, 0.0, 0.85, 0.0, "Speckle"),
        ("Granite", 0x6c6a6c, 0.0, 0.25, 0.0, "Speckle"),
    ]),
];

/// The built-in appearances by group.
pub fn library() -> Vec<(&'static str, Vec<Named>)> {
    let named = |(name, hex, metal, roughness, clear, texture): &Row| Named {
        name: (*name).into(),
        look: Look {
            rgb: [16, 8, 0].map(|s| (hex >> s & 0xff) as f32 / 255.0),
            surface: Surface { metal: *metal, roughness: *roughness, clear: *clear },
            texture: (*texture).into(),
        },
    };
    LIBRARY.iter().map(|(g, rows)| (*g, rows.iter().map(named).collect())).collect()
}

/// A built-in appearance by name.
pub fn by_name(name: &str) -> Option<Look> {
    library().into_iter().flat_map(|g| g.1).find(|n| n.name.eq_ignore_ascii_case(name)).map(|n| n.look)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_holds_good_looks_under_different_names() {
        let all: Vec<Named> = library().into_iter().flat_map(|g| g.1).collect();
        assert_eq!(all.len(), 48);
        for (i, n) in all.iter().enumerate() {
            n.look.check().unwrap_or_else(|e| panic!("{}: {e}", n.name));
            assert!(all[..i].iter().all(|o| o.name != n.name && o.look != n.look), "{} is there twice", n.name);
        }
        assert_eq!(by_name("gloss red").unwrap().rgb[0], 0xb8 as f32 / 255.0);
        let bad = |f: &dyn Fn(&mut Look)| {
            let mut l = by_name("Gold").unwrap();
            f(&mut l);
            l.check().is_err()
        };
        assert!(bad(&|l| l.rgb[1] = 1.2) && bad(&|l| l.surface.roughness = f32::NAN) && bad(&|l| l.surface.clear = -0.1) && bad(&|l| l.texture = "Marble".into()));
    }
}
