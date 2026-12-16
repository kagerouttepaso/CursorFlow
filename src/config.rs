use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[repr(usize)]
pub enum Kind {
    #[default]
    Flow,
    Silk,
    Aurora,
    Comet,
    Ink,
    Wake,
    Mercury,
    Arc,
}

impl Kind {
    pub const ALL: [Self; 8] = [
        Self::Flow,
        Self::Silk,
        Self::Aurora,
        Self::Comet,
        Self::Ink,
        Self::Wake,
        Self::Mercury,
        Self::Arc,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Flow => "Flow",
            Self::Silk => "Silk",
            Self::Aurora => "Aurora",
            Self::Comet => "Comet",
            Self::Ink => "Ink",
            Self::Wake => "Wake",
            Self::Mercury => "Mercury",
            Self::Arc => "Arc",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Flow => "すっと消える一筋の光",
            Self::Silk => "ひるがえる絹の光沢",
            Self::Aurora => "動きに沿って傾く光の幕",
            Self::Comet => "星の粒をまとう彗星",
            Self::Ink => "筆の勢いで墨が弾ける",
            Self::Wake => "左右に広がり、重なり合う引き波",
            Self::Mercury => "伸びては粒に分かれる液体金属",
            Self::Arc => "動きで帯電し、空間を走る稲妻",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Color {
    #[default]
    Original,
    System,
    SystemComplement,
    Fixed([u8; 3]),
}

impl Color {
    pub fn follows_accent(self) -> bool {
        matches!(self, Self::System | Self::SystemComplement)
    }
}

fn luminance(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(|channel| {
        let v = f32::from(channel) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

// 壁紙由来のくすんだ色でも、色相を半周ずらした先で彩度を確保する。
// 無彩色に近く色相が不安定なときは、暗い背景に黄、明るい背景に青を使う。
fn complement(accent: [u8; 3]) -> [u8; 3] {
    let hi = *accent.iter().max().unwrap();
    let span = hi - accent.iter().min().unwrap();
    let light = luminance(accent);
    let dark_background = light < 0.18;
    let hue = if span < 16 {
        if dark_background {
            [255, 215, 48]
        } else {
            [40, 87, 255]
        }
    } else {
        accent.map(|v| 40 + (215. * f32::from(hi - v) / f32::from(span)).round() as u8)
    };
    // 補色でも同じ明るさになり得る。元のアクセント色と主色の比が
    // 3:1 になるまで、色相を保ったまま白または黒に寄せる。
    let target = if dark_background { 255. } else { 0. };
    for step in 0..=16 {
        let rgb = hue.map(|v| {
            let x = f32::from(v);
            (x + (target - x) * step as f32 / 16.).round() as u8
        });
        let y = luminance(rgb);
        if light.max(y) + 0.05 >= 3. * (light.min(y) + 0.05) {
            return rgb;
        }
    }
    [target as u8; 3]
}

#[derive(Clone, Debug, Default)]
pub struct Preset {
    // インストールの有無は実行中のパスで決め、共有の設定から復元しない。
    pub installed: bool,
    pub disable_updates: bool,
    pub skipped_version: Option<String>,
    pub kind: Kind,
    pub style: crate::effects::Style,
    pub trail: TrailConfig,
    pub shake: ShakeConfig,
    accent: Option<[u8; 3]>,
    // 編集中の設定は trail のみ。ここには非選択の設定を保持する。
    others: BTreeMap<Kind, TrailConfig>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Saved {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    disable_updates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped_version: Option<String>,
    kind: Kind,
    profiles: BTreeMap<Kind, TrailConfig>,
    shake: ShakeConfig,
    // 普段の軌跡を出さず、マウスを振ったときだけ表示する。全プリセット共通。
    shake_only: bool,
    // 旧版の軌跡設定を初回読み込みで Flow に引き継ぐ。
    #[serde(skip_serializing)]
    trail: Option<TrailConfig>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct TrailConfig {
    color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_fixed: Option<[u8; 3]>,
    #[serde(skip)]
    pub enabled: bool,
    pub lifetime: f32,
    pub half_width: f32,
    pub smoothing: f32,
}

impl Default for TrailConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            color: Color::Original,
            last_fixed: None,
            lifetime: 0.245,
            half_width: 10.5,
            smoothing: 0.7,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ShakeConfig {
    pub threshold: f32,
    #[serde(skip)]
    pub window: f32,
    pub min_span: f32,
    #[serde(skip)]
    pub min_ratio: f32,
    #[serde(skip)]
    pub attack: f32,
    #[serde(skip)]
    pub release: f32,
    pub dim: f32,
}

impl Default for ShakeConfig {
    fn default() -> Self {
        Self {
            threshold: 2800.,
            window: 0.45,
            min_span: 260.,
            min_ratio: 2.2,
            attack: 0.034,
            release: 0.40,
            dim: 0.31,
        }
    }
}

pub struct Slider {
    pub title: &'static str,
    pub min: i32,
    pub max: i32,
    pub units: f32,
    pub suffix: &'static str,
    pub digits: usize,
    pub field: fn(&mut Preset) -> &mut f32,
}

pub const SLIDERS: [Slider; 6] = [
    Slider {
        title: "必要な移動距離",
        min: 1000,
        max: 6000,
        units: 1.,
        suffix: " px",
        digits: 0,
        field: |p| &mut p.shake.threshold,
    },
    Slider {
        title: "最小の振り幅",
        min: 150,
        max: 3000,
        units: 1.,
        suffix: " px",
        digits: 0,
        field: |p| &mut p.shake.min_span,
    },
    Slider {
        title: "滑らかさ",
        min: 0,
        max: 100,
        units: 100.,
        suffix: "%",
        digits: 0,
        field: |p| &mut p.trail.smoothing,
    },
    Slider {
        title: "光の太さ",
        min: 30,
        max: 180,
        units: 10.,
        suffix: " px",
        digits: 1,
        field: |p| &mut p.trail.half_width,
    },
    Slider {
        title: "光が残る時間",
        min: 120,
        max: 500,
        units: 1000.,
        suffix: " 秒",
        digits: 3,
        field: |p| &mut p.trail.lifetime,
    },
    Slider {
        title: "周囲の暗さ",
        min: 0,
        max: 50,
        units: 100.,
        suffix: "%",
        digits: 0,
        field: |p| &mut p.shake.dim,
    },
];

impl Slider {
    pub fn position(&self, cfg: &mut Preset) -> i32 {
        (*(self.field)(cfg) * self.units).round() as i32
    }
    pub fn set(&self, cfg: &mut Preset, position: i32) {
        *(self.field)(cfg) = position.clamp(self.min, self.max) as f32 / self.units;
    }
    pub fn label(&self, position: i32) -> String {
        let value = if self.digits == 0 {
            position as f32
        } else {
            position as f32 / self.units
        };
        format!("{:.*}{}", self.digits, value, self.suffix)
    }
}

impl Preset {
    pub fn path() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("CursorFlow/config.json"))
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let saved: Saved = serde_json::from_slice(&fs::read(path)?)?;
        let mut cfg = Self {
            disable_updates: saved.disable_updates,
            skipped_version: saved.skipped_version,
            kind: saved.kind,
            others: saved.profiles,
            shake: saved.shake,
            ..Self::default()
        };
        if let Some(old) = saved.trail {
            cfg.others.entry(Kind::Flow).or_insert(old);
        }
        cfg.trail = cfg.others.remove(&cfg.kind).unwrap_or_default();
        cfg.trail.enabled = !saved.shake_only;
        let selected = cfg.kind;
        for kind in Kind::ALL {
            cfg.select(kind);
            for slider in SLIDERS {
                let pos = slider.position(&mut cfg);
                slider.set(&mut cfg, pos);
            }
        }
        cfg.select(selected);
        cfg.refresh_style();
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut profiles = self.others.clone();
        profiles.insert(self.kind, self.trail.clone());
        let saved = Saved {
            disable_updates: self.disable_updates,
            skipped_version: self.skipped_version.clone(),
            kind: self.kind,
            profiles,
            shake: self.shake.clone(),
            shake_only: !self.trail.enabled,
            trail: None,
        };
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&saved)?)?;
        fs::rename(tmp, path)
    }

    pub fn select(&mut self, kind: Kind) {
        if self.kind == kind {
            return;
        }
        let enabled = self.trail.enabled;
        let next = self.others.remove(&kind).unwrap_or_else(|| TrailConfig {
            color: Color::Original,
            last_fixed: None,
            ..self.trail.clone()
        });
        self.others
            .insert(self.kind, std::mem::replace(&mut self.trail, next));
        self.trail.enabled = enabled;
        self.kind = kind;
        self.refresh_style();
    }

    pub fn color(&self) -> Color {
        self.trail.color
    }

    pub fn rgb(&self) -> [u8; 3] {
        self.style.core.map(|v| (v * 255.).round() as u8)
    }

    pub fn set_color(&mut self, color: Color) {
        if let Color::Fixed(rgb) = self.trail.color {
            self.trail.last_fixed = Some(rgb);
        }
        if matches!(color, Color::Fixed(_)) {
            self.trail.last_fixed = None;
        }
        self.trail.color = color;
        self.refresh_style();
    }

    pub fn fixed_rgb(&self) -> Option<[u8; 3]> {
        match self.trail.color {
            Color::Fixed(rgb) => Some(rgb),
            _ => self.trail.last_fixed,
        }
    }

    pub fn set_accent(&mut self, accent: [u8; 3]) -> bool {
        if self.accent == Some(accent) {
            return false;
        }
        self.accent = Some(accent);
        self.refresh_style();
        true
    }

    fn refresh_style(&mut self) {
        let rgb = match self.trail.color {
            Color::Original => None,
            Color::System => self.accent,
            Color::SystemComplement => self.accent.map(complement),
            Color::Fixed(rgb) => Some(rgb),
        };
        self.style = crate::effects::Style::for_kind(self.kind, rgb);
    }

    pub fn reset_trail(&mut self) {
        self.trail = TrailConfig {
            enabled: self.trail.enabled,
            ..Default::default()
        };
        self.refresh_style();
    }

    pub fn reset_shake(&mut self) {
        self.shake = ShakeConfig::default();
    }
}

#[test]
fn complement_keeps_a_distinct_hue_and_luminance() {
    for r in (0..=255).step_by(17) {
        for g in (0..=255).step_by(17) {
            for b in (0..=255).step_by(17) {
                let accent = [r, g, b];
                let other = complement(accent);
                let (a, c) = (luminance(accent), luminance(other));
                assert!(
                    a.max(c) + 0.05 >= 3. * (a.min(c) + 0.05),
                    "{accent:?} {other:?}"
                );
                if r == g && g == b {
                    assert_ne!(other[0], other[2]);
                } else {
                    // 色相を半周ずらすと、最大の成分と最小の成分が入れ替わる。
                    for i in 0..3 {
                        for j in 0..3 {
                            assert_eq!(accent[i].cmp(&accent[j]), other[j].cmp(&other[i]));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn aurora_always_pairs_the_selected_hue_with_another_hue() {
    let mut cfg = Preset::default();
    cfg.select(Kind::Aurora);
    let original = cfg.style.edge;
    for rgb in [
        [0, 120, 212],
        [255, 77, 128],
        [254, 188, 16],
        [121, 230, 170],
    ] {
        cfg.set_accent(rgb);
        for mode in [Color::Fixed(rgb), Color::System] {
            cfg.set_color(mode);
            assert_eq!(cfg.rgb(), rgb);
            let [r, g, b] = cfg.style.core;
            let [u, v, w] = cfg.style.edge;
            // 同じ色を単に暗くした場合、2色の外積はゼロになる。
            assert!((r * v - g * u).abs() + (r * w - b * u).abs() + (g * w - b * v).abs() > 0.25);
        }
    }
    cfg.set_color(Color::Original);
    assert_eq!(cfg.style.edge, original);
}

#[test]
fn legacy_flow_and_individual_colors_survive_switches_and_restart() {
    let path =
        std::env::temp_dir().join(format!("CursorFlow-{}-profiles.json", std::process::id()));
    fs::write(&path,br#"{"trail":{"lifetime":0.3,"half_width":10.2,"smoothing":0.8},"shake":{"threshold":5000,"min_span":1500,"dim":0.3}}"#).unwrap();
    let mut cfg = Preset::load(&path).unwrap();
    assert_eq!(cfg.kind, Kind::Flow);
    assert!(cfg.trail.enabled);
    assert_eq!(cfg.color(), Color::Original);
    cfg.trail.enabled = false;
    cfg.select(Kind::Silk);
    assert!(!cfg.trail.enabled);
    cfg.trail.half_width = 16.;
    cfg.set_color(Color::Fixed([8, 115, 199]));
    cfg.select(Kind::Comet);
    cfg.set_color(Color::SystemComplement);
    cfg.select(Kind::Wake);
    cfg.set_color(Color::Fixed([22, 198, 201]));
    cfg.select(Kind::Mercury);
    cfg.trail.half_width = 12.4;
    cfg.select(Kind::Arc);
    cfg.set_color(Color::SystemComplement);
    cfg.select(Kind::Ink);
    cfg.set_color(Color::Fixed([81, 84, 98]));
    cfg.set_color(Color::System);
    cfg.set_accent([123, 0, 32]);
    assert_eq!(cfg.rgb(), [123, 0, 32]);
    cfg.save(&path).unwrap();
    let mut loaded = Preset::load(&path).unwrap();
    assert!(!loaded.trail.enabled);
    assert_eq!(loaded.kind, Kind::Ink);
    assert_eq!(loaded.color(), Color::System);
    loaded.set_accent([65, 32, 105]);
    assert_eq!(loaded.rgb(), [65, 32, 105]);
    assert_eq!(loaded.fixed_rgb(), Some([81, 84, 98]));
    loaded.select(Kind::Wake);
    assert_eq!(loaded.rgb(), [22, 198, 201]);
    loaded.select(Kind::Mercury);
    assert_eq!(loaded.trail.half_width, 12.4);
    loaded.select(Kind::Arc);
    assert_eq!(loaded.rgb(), complement([65, 32, 105]));
    loaded.select(Kind::Comet);
    assert_eq!(loaded.color(), Color::SystemComplement);
    assert_eq!(loaded.rgb(), complement([65, 32, 105]));
    loaded.set_accent([0, 120, 212]);
    assert_eq!(loaded.rgb(), complement([0, 120, 212]));
    loaded.select(Kind::Silk);
    assert_eq!(loaded.trail.half_width, 16.);
    loaded.set_accent([4, 18, 3]);
    assert_eq!(loaded.rgb(), [8, 115, 199]);
    loaded.reset_trail();
    loaded.select(Kind::Flow);
    assert_eq!(loaded.trail.half_width, 10.2);
    assert_eq!(loaded.trail.smoothing, 0.8);
    assert_eq!(loaded.trail.lifetime, 0.3);
    assert_eq!(loaded.shake.min_span, 1500.);
    assert_eq!(loaded.shake.threshold, 5000.);
    assert_eq!(loaded.shake.dim, 0.3);
    fs::remove_file(path).unwrap();
}

#[test]
fn settings_round_trip_clamp_and_restore_defaults() {
    let path = std::env::temp_dir().join(format!("CursorFlow-{}-test.json", std::process::id()));
    let mut cfg = Preset::default();
    cfg.trail.enabled = false;
    for s in SLIDERS {
        s.set(&mut cfg, s.max);
    }
    cfg.save(&path).unwrap();
    let mut loaded = Preset::load(&path).unwrap();
    // マウスを振ったときだけ表示する設定も、再起動後に保つ。
    assert!(!loaded.trail.enabled);
    for s in SLIDERS {
        assert_eq!(s.position(&mut loaded), s.max);
    }
    fs::write(&path, br#"{"shake":{"threshold":-3}}"#).unwrap();
    let loaded = Preset::load(&path).unwrap();
    assert_eq!(loaded.shake.threshold, 1000.);
    assert_eq!(loaded.shake.min_span, 260.);
    Preset::default().save(&path).unwrap();
    assert_eq!(Preset::load(&path).unwrap().shake.threshold, 2800.);
    fs::remove_file(path).unwrap();
}
