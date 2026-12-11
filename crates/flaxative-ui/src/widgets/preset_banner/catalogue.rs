//! The built-in name banners as recipes (preset banners spec §5.1, §5.2): plain data, no
//! picture file, nothing downloaded. Every recipe here is original to this project; colours
//! and numbers were chosen for it (spec §5.2, "Licences").
//!
//! A recipe is a base (a linear or radial gradient of 2 to 4 stops, written as sRGB hex and
//! mixed in OKLab), at most three overlays (a pattern from a closed set, its ink and alpha; a
//! personal recipe up to [`MAX_PERSONAL_OVERLAYS`]) and a finish (a satin band and corner
//! shading). [`super::paint`] draws it at any size.
//!
//! **Personal recipes** ([`personal`], personal presets spec 2026-12-09) are banners the server
//! accepts only from the users it assigns them to: every member row draws one a member wears
//! ([`get`] finds them), and the picker offers one only to its owners (the loaded cosmetics'
//! `personal_presets`). [`all`] stays the twenty shared ones, the server's list.
//!
//! Coordinates: `u` runs from the row's left edge (0) to its right edge (1), `v` from its top
//! (0) to its bottom (1). Lengths (pitches, radii, amplitudes) are in row heights, so a pattern
//! keeps its look at every row height; positions given as `(u, v)` follow the row's width.
//!
//! The rules every recipe keeps (spec §5.1, pinned by `tests/preset_art.rs`): nothing reads as a
//! flag (no stripes of different hues, no three hard stops, no rainbow, no symbol, no text);
//! muted (mean luma 0.10 to 0.60, `pearl` at most 0.80; no colour above an OKLCH chroma of
//! 0.19); the detail on the right (the painter fades every overlay in over `u` 0.22 to 0.50,
//! under the name the row's dimming covers anyway); nothing finer than 1.5 px at the row's size.

use flaxative_i18n::msg;

/// The picker's groups, shown in this order: the owner's personal recipes first, then the
/// three shared groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    /// A personal recipe ([`personal`]): shown only to the users the server assigns it to.
    Personal,
    Gradient,
    Pattern,
    Tone,
}

/// How a preset moves on the hovered row (spec §5.3; drawn from the still's texture).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionKind {
    None,
    /// A soft light band crosses the row.
    Sheen,
    /// The picture drifts through a slow two-wave displacement.
    Flow,
    /// Pixels brighter than their surroundings pulse.
    Twinkle,
}

/// One stop of a gradient: where it lies along the gradient (0 to 1) and its colour as sRGB
/// hex (`0xRRGGBB`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: u32,
}

/// A recipe's base: a gradient over the whole row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Base {
    /// Along `angle` degrees (0: left to right; 90: bottom to top), from one corner of the row
    /// to the opposite one, as a CSS `linear-gradient` in the row's box.
    Linear { angle: f32, stops: &'static [Stop] },
    /// Around `centre` (`(u, v)`), reaching the last stop at `radius` row heights.
    Radial {
        centre: (f32, f32),
        radius: f32,
        stops: &'static [Stop],
    },
}

impl Base {
    /// The base's stops.
    #[must_use]
    pub fn stops(&self) -> &'static [Stop] {
        match *self {
            Base::Linear { stops, .. } | Base::Radial { stops, .. } => stops,
        }
    }
}

/// The shape an overlay lays its ink in. Each is a distance function smoothed over one texture
/// pixel, or a smooth field; positions that look random come from an integer hash of `seed`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pattern {
    /// Parallel bands across `angle` degrees, `period` row heights apart, `duty` of the period
    /// inked.
    Stripes { angle: f32, period: f32, duty: f32 },
    /// A square grid `pitch` row heights apart, every `major_every`th line stronger.
    Grid { pitch: f32, major_every: u32 },
    /// A staggered grid of dots `pitch` apart whose size grows towards the right by `grow`.
    Dots { pitch: f32, grow: f32 },
    /// A fine diagonal weave of soft bumps `pitch` apart.
    Weave { pitch: f32 },
    /// `count` wavy lines spread over `band` (top and bottom `v`), each wandering by
    /// `amplitude` row heights over a `wavelength`: wave lines, or contour lines when they
    /// fill the row.
    Lines {
        count: u32,
        amplitude: f32,
        wavelength: f32,
        band: (f32, f32),
    },
    /// `count` stars of three sizes, scattered over the right of the row between the top and
    /// bottom `v` of `band`.
    Stars {
        seed: u32,
        count: u32,
        band: (f32, f32),
    },
    /// Value noise of two octaves, `scale` row heights across and down: a cloud, or curtains
    /// when it is much taller than wide.
    Cloud { seed: u32, scale: (f32, f32) },
    /// A ground grid receding to a horizon at `origin` (`(u, v)`), `count` rays across.
    Rays { origin: (f32, f32), count: u32 },
    /// Fine horizontal streaks, as of brushed metal.
    Brush { seed: u32 },
    /// A soft round glow around `centre` (`(u, v)`), fading out over `radius` row heights.
    Glow { centre: (f32, f32), radius: f32 },
    /// A row of towers standing on the row's bottom edge, from `u = from` to the right edge:
    /// each 0.18 to 0.32 row heights wide and 0.20 to 0.46 tall, 0.04 to 0.14 apart, topped
    /// flat, with a dome (a half disc) or with a spire (a triangle 0.12 tall), all by `seed`.
    Skyline { seed: u32, from: f32 },
    /// The lit windows of the [`Pattern::Skyline`] of the same `seed` and `from` (the same
    /// towers): a grid inset from each tower's edges, about half of its windows lit, by `seed`.
    Windows { seed: u32, from: f32 },
    /// A planet or a moon: a disc of `radius` row heights around `centre`, given as row heights
    /// left of the row's right edge and `v` (so it stays on the row's right at every width),
    /// its ink shading towards `shade` (sRGB hex) from its top to its bottom (`shade` equal to
    /// the ink: a flat disc).
    Disc {
        centre: (f32, f32),
        radius: f32,
        shade: u32,
    },
    /// The thin elliptical ring of the [`Pattern::Disc`] of the same `centre` and `radius`
    /// (2.0 times its radius across, 0.42 times tall, turned by `tilt` degrees): its front
    /// half over the disc, its back half hidden behind it. Draw it after the disc.
    Ring {
        centre: (f32, f32),
        radius: f32,
        tilt: f32,
    },
}

/// A pattern in `ink` (sRGB hex) at `alpha` (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlay {
    pub pattern: Pattern,
    pub ink: u32,
    pub alpha: f32,
}

/// The finish over everything: a leaning lighter band (`satin`, at most [`MAX_SATIN`]) and
/// shading towards the corners (`corner`, at most [`MAX_CORNER`]), as factors on the light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    pub satin: f32,
    pub corner: f32,
}

/// The satin band's most: +8 % (spec §5.2).
pub const MAX_SATIN: f32 = 0.08;
/// The corner shading's most: 12 % (spec §5.2).
pub const MAX_CORNER: f32 = 0.12;
/// The most overlays a shared recipe has.
pub const MAX_OVERLAYS: usize = 3;
/// The most overlays a personal recipe ([`Group::Personal`]) has.
pub const MAX_PERSONAL_OVERLAYS: usize = 6;

/// A built-in banner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    /// The wire code.
    pub code: &'static str,
    /// The picker's name, source text (marked with `msg!`; the picker shows it with `t`).
    pub name: &'static str,
    pub group: Group,
    pub base: Base,
    pub overlays: &'static [Overlay],
    pub finish: Finish,
    pub motion: MotionKind,
}

impl Recipe {
    /// The most overlays this recipe may have: [`MAX_PERSONAL_OVERLAYS`] for a personal one,
    /// [`MAX_OVERLAYS`] otherwise. The painter draws no more.
    #[must_use]
    pub fn max_overlays(&self) -> usize {
        if self.group == Group::Personal {
            MAX_PERSONAL_OVERLAYS
        } else {
            MAX_OVERLAYS
        }
    }
}

const fn stop(at: f32, color: u32) -> Stop {
    Stop { at, color }
}

/// The finish most recipes have: a faint band and a little corner shading.
const SOFT: Finish = Finish {
    satin: 0.04,
    corner: 0.08,
};

static ALL: [Recipe; 20] = [
    // Gradients.
    Recipe {
        code: "borealis",
        name: msg!("Borealis"),
        group: Group::Gradient,
        base: Base::Linear {
            angle: 10.0,
            stops: &[
                stop(0.0, 0x0c_2630),
                stop(0.3, 0x0f_2d36),
                stop(0.65, 0x16_4a46),
                stop(1.0, 0x3b_3570),
            ],
        },
        overlays: &[
            Overlay {
                pattern: Pattern::Cloud {
                    seed: 7,
                    scale: (0.55, 3.0),
                },
                ink: 0x5f_c49c,
                alpha: 0.42,
            },
            Overlay {
                pattern: Pattern::Cloud {
                    seed: 31,
                    scale: (0.75, 4.5),
                },
                ink: 0x8a_74c8,
                alpha: 0.30,
            },
        ],
        finish: SOFT,
        motion: MotionKind::Flow,
    },
    Recipe {
        code: "sunset",
        name: msg!("Sunset"),
        group: Group::Gradient,
        base: Base::Linear {
            angle: 0.0,
            stops: &[
                stop(0.0, 0x24_2050),
                stop(0.55, 0x74_2c62),
                stop(1.0, 0xb8_6240),
            ],
        },
        overlays: &[],
        finish: SOFT,
        motion: MotionKind::Sheen,
    },
    Recipe {
        code: "ocean",
        name: msg!("Ocean"),
        group: Group::Gradient,
        base: Base::Linear {
            angle: 15.0,
            stops: &[stop(0.0, 0x0d_1b3d), stop(1.0, 0x1d_6884)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Lines {
                count: 3,
                amplitude: 0.035,
                wavelength: 1.1,
                band: (0.58, 0.9),
            },
            ink: 0x8c_d0e0,
            alpha: 0.26,
        }],
        finish: SOFT,
        motion: MotionKind::Flow,
    },
    Recipe {
        code: "ember",
        name: msg!("Ember"),
        group: Group::Gradient,
        base: Base::Radial {
            centre: (1.0, 1.15),
            radius: 3.6,
            stops: &[
                stop(0.0, 0x9a_3a22),
                stop(0.4, 0x4e_1a18),
                stop(1.0, 0x24_1012),
            ],
        },
        overlays: &[Overlay {
            pattern: Pattern::Glow {
                centre: (0.9, 1.0),
                radius: 0.75,
            },
            ink: 0xc8_5a30,
            alpha: 0.5,
        }],
        finish: SOFT,
        motion: MotionKind::Flow,
    },
    Recipe {
        code: "forest",
        name: msg!("Forest"),
        group: Group::Gradient,
        base: Base::Linear {
            angle: 15.0,
            stops: &[stop(0.0, 0x10_261c), stop(1.0, 0x3c_5628)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Glow {
                centre: (0.85, -0.1),
                radius: 0.8,
            },
            ink: 0xd2_dfc0,
            alpha: 0.2,
        }],
        finish: SOFT,
        motion: MotionKind::Sheen,
    },
    Recipe {
        code: "dusk",
        name: msg!("Dusk"),
        group: Group::Gradient,
        base: Base::Linear {
            angle: 30.0,
            stops: &[stop(0.0, 0x2c_3858), stop(1.0, 0x86_5670)],
        },
        overlays: &[],
        finish: SOFT,
        motion: MotionKind::Sheen,
    },
    Recipe {
        code: "grape",
        name: msg!("Grape"),
        group: Group::Gradient,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x2a_1433), stop(1.0, 0x5c_2852)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Glow {
                centre: (0.8, 0.5),
                radius: 0.9,
            },
            ink: 0xb6_5a88,
            alpha: 0.5,
        }],
        finish: SOFT,
        motion: MotionKind::Sheen,
    },
    // Patterns.
    Recipe {
        code: "carbon",
        name: msg!("Carbon"),
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x1c_1d20), stop(1.0, 0x26_282c)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Weave { pitch: 0.09 },
            ink: 0x4e_5158,
            alpha: 0.55,
        }],
        finish: SOFT,
        motion: MotionKind::Sheen,
    },
    Recipe {
        code: "blueprint",
        name: msg!("Blueprint"),
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x17_3560), stop(1.0, 0x1d_4478)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Grid {
                pitch: 0.2,
                major_every: 5,
            },
            ink: 0xc4_d8f0,
            alpha: 0.3,
        }],
        finish: SOFT,
        motion: MotionKind::None,
    },
    Recipe {
        code: "halftone",
        name: msg!("Halftone"),
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x14_1a3f), stop(1.0, 0x1b_2252)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Dots {
                pitch: 0.17,
                grow: 1.0,
            },
            ink: 0xa4_3e78,
            alpha: 0.85,
        }],
        finish: SOFT,
        motion: MotionKind::None,
    },
    Recipe {
        code: "awning",
        name: msg!("Awning"),
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x5e_3024), stop(1.0, 0x6e_3a2a)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Stripes {
                angle: 60.0,
                period: 0.6,
                duty: 0.5,
            },
            ink: 0x8a_4d36,
            alpha: 0.9,
        }],
        finish: SOFT,
        motion: MotionKind::None,
    },
    Recipe {
        code: "starfield",
        name: msg!("Starfield"),
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x0b_0f24), stop(1.0, 0x13_183a)],
        },
        overlays: &[
            Overlay {
                pattern: Pattern::Cloud {
                    seed: 11,
                    scale: (0.9, 0.9),
                },
                ink: 0x48_3474,
                alpha: 0.5,
            },
            Overlay {
                pattern: Pattern::Stars {
                    seed: 3,
                    count: 44,
                    band: (0.06, 0.94),
                },
                ink: 0xe6_eaff,
                alpha: 0.95,
            },
        ],
        finish: SOFT,
        motion: MotionKind::Twinkle,
    },
    Recipe {
        code: "topo",
        name: msg!("Contours"),
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x26_2a1a), stop(1.0, 0x33_3922)],
        },
        overlays: &[Overlay {
            pattern: Pattern::Lines {
                count: 7,
                amplitude: 0.09,
                wavelength: 1.7,
                band: (0.04, 0.96),
            },
            ink: 0xc2_b085,
            alpha: 0.34,
        }],
        finish: SOFT,
        motion: MotionKind::Flow,
    },
    Recipe {
        code: "synthwave",
        name: msg!("Synthwave"),
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0x18_1236), stop(1.0, 0x2e_1a50)],
        },
        overlays: &[
            Overlay {
                pattern: Pattern::Glow {
                    centre: (0.74, 0.56),
                    radius: 0.62,
                },
                ink: 0xa8_4878,
                alpha: 0.6,
            },
            Overlay {
                pattern: Pattern::Rays {
                    origin: (0.74, 0.56),
                    count: 9,
                },
                ink: 0xc0_5a92,
                alpha: 0.6,
            },
        ],
        finish: SOFT,
        motion: MotionKind::Sheen,
    },
    // Tones.
    Recipe {
        code: "graphite",
        name: msg!("Graphite"),
        group: Group::Tone,
        base: Base::Linear {
            angle: 20.0,
            stops: &[stop(0.0, 0x2a_2c30), stop(1.0, 0x3a_3d42)],
        },
        overlays: &[],
        finish: Finish {
            satin: MAX_SATIN,
            corner: 0.08,
        },
        motion: MotionKind::Sheen,
    },
    Recipe {
        code: "crimson",
        name: msg!("Crimson"),
        group: Group::Tone,
        base: Base::Linear {
            angle: 35.0,
            stops: &[stop(0.0, 0x3a_0c12), stop(1.0, 0x7a_1c26)],
        },
        overlays: &[],
        finish: SOFT,
        motion: MotionKind::None,
    },
    Recipe {
        code: "cobalt",
        name: msg!("Cobalt"),
        group: Group::Tone,
        base: Base::Linear {
            angle: 35.0,
            stops: &[stop(0.0, 0x0f_1d48), stop(1.0, 0x1f_4396)],
        },
        overlays: &[],
        finish: SOFT,
        motion: MotionKind::None,
    },
    Recipe {
        code: "emerald",
        name: msg!("Emerald"),
        group: Group::Tone,
        base: Base::Linear {
            angle: 35.0,
            stops: &[stop(0.0, 0x0b_3022), stop(1.0, 0x16_6a48)],
        },
        overlays: &[],
        finish: SOFT,
        motion: MotionKind::None,
    },
    Recipe {
        code: "gold",
        name: msg!("Gold"),
        group: Group::Tone,
        base: Base::Linear {
            angle: 0.0,
            stops: &[
                stop(0.0, 0x6e_5022),
                stop(0.3, 0x74_5626),
                stop(0.8, 0xa2_7e3c),
                stop(1.0, 0x8c_6c2e),
            ],
        },
        overlays: &[Overlay {
            pattern: Pattern::Brush { seed: 5 },
            ink: 0xe0_c27e,
            alpha: 0.2,
        }],
        finish: Finish {
            satin: MAX_SATIN,
            corner: 0.08,
        },
        motion: MotionKind::Sheen,
    },
    Recipe {
        code: "pearl",
        name: msg!("Pearl"),
        group: Group::Tone,
        base: Base::Linear {
            angle: 0.0,
            stops: &[stop(0.0, 0xba_b2ac), stop(1.0, 0xca_c2ba)],
        },
        overlays: &[
            Overlay {
                pattern: Pattern::Cloud {
                    seed: 19,
                    scale: (1.1, 0.7),
                },
                ink: 0xe0_c4d8,
                alpha: 0.45,
            },
            Overlay {
                pattern: Pattern::Cloud {
                    seed: 23,
                    scale: (1.3, 0.8),
                },
                ink: 0xbc_d0e6,
                alpha: 0.4,
            },
        ],
        finish: Finish {
            satin: MAX_SATIN,
            corner: 0.04,
        },
        motion: MotionKind::Sheen,
    },
];

/// The personal recipes (personal presets spec 2026-12-09), each worn only by the users the
/// server assigns it to. Their colours come from the owner's own profile banner, toned to the
/// catalogue's rules.
static PERSONAL: [Recipe; 1] = [Recipe {
    code: "spacecity",
    name: msg!("Space City"),
    group: Group::Personal,
    // The night sky: a magenta horizon at the bottom, violet, then deep indigo at the top.
    base: Base::Linear {
        angle: 90.0,
        stops: &[
            stop(0.0, 0x7a_3470),
            stop(0.35, 0x3c_1a5e),
            stop(1.0, 0x17_0b30),
        ],
    },
    overlays: &[
        Overlay {
            pattern: Pattern::Stars {
                seed: 41,
                count: 26,
                band: (0.06, 0.48),
            },
            ink: 0xf0_e2c4,
            alpha: 0.85,
        },
        // The ringed planet: the disc, then its ring (the back half hidden by the disc).
        Overlay {
            pattern: Pattern::Disc {
                centre: (0.55, 0.40),
                radius: 0.25,
                shade: 0xa8_5468,
            },
            ink: 0xc0_7a52,
            alpha: 0.95,
        },
        Overlay {
            pattern: Pattern::Ring {
                centre: (0.55, 0.40),
                radius: 0.25,
                tilt: -14.0,
            },
            ink: 0xd9_b48a,
            alpha: 0.9,
        },
        // The moon.
        Overlay {
            pattern: Pattern::Disc {
                centre: (1.25, 0.20),
                radius: 0.055,
                shade: 0xa8_cbbd,
            },
            ink: 0xa8_cbbd,
            alpha: 0.9,
        },
        Overlay {
            pattern: Pattern::Skyline {
                seed: 7,
                from: 0.42,
            },
            ink: 0x18_434f,
            alpha: 0.95,
        },
        Overlay {
            pattern: Pattern::Windows {
                seed: 7,
                from: 0.42,
            },
            ink: 0xd8_bd6a,
            alpha: 0.9,
        },
    ],
    finish: SOFT,
    motion: MotionKind::Twinkle,
}];

/// The twenty, in the server's list's order (spec §4.1): the gradients, the patterns, the
/// tones.
#[must_use]
pub fn all() -> &'static [Recipe] {
    &ALL
}

/// The personal recipes, in the picker's order (shown only to their owners).
#[must_use]
pub fn personal() -> &'static [Recipe] {
    &PERSONAL
}

/// The recipe of `code`, shared or personal, when this build has one: a member row draws any
/// preset a member wears.
#[must_use]
pub fn get(code: &str) -> Option<&'static Recipe> {
    ALL.iter()
        .chain(PERSONAL.iter())
        .find(|recipe| recipe.code == code)
}

/// The shared recipes of each group, in the picker's order (the personal ones are
/// [`personal`]).
#[must_use]
pub fn groups() -> [(Group, &'static [Recipe]); 3] {
    let (gradients, rest) = ALL.split_at(7);
    let (patterns, tones) = rest.split_at(7);
    [
        (Group::Gradient, gradients),
        (Group::Pattern, patterns),
        (Group::Tone, tones),
    ]
}
