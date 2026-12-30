//! 表裏の面付け、折った後の読み順、配置寸法はプレビューと印刷で共有する。
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Single,
    Long,
    Short,
    #[default]
    Booklet,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    #[default]
    Auto,
    Portrait,
    Landscape,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Scale {
    #[default]
    Fit,
    Shrink,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Binding {
    None,
    Left,
    Right,
    Top,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub mode: Mode,
    pub right: bool,
    pub color: bool,
    pub orientation: Orientation,
    pub scale: Scale,
    pub range: String,
    pub copies: u16,
    pub margin: u16,
    // すでに 8|1, 2|7 … の並びで保存された原稿。再面付けはしない。
    pub imposed: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Booklet,
            right: false,
            color: false,
            orientation: Orientation::Auto,
            scale: Scale::Fit,
            range: String::new(),
            copies: 1,
            margin: 5,
            imposed: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Size {
    pub w: f64,
    pub h: f64,
}

// The source PDF can have any dimensions. Only the output orientation varies.
const A4_PORTRAIT: Size = Size { w: 210., h: 297. };
const A4_LANDSCAPE: Size = Size { w: 297., h: 210. };

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct Leaf {
    pub page: usize,   // PDFのページ番号。0 は補った白紙
    pub part: u8,      // 0 全体、1 左半分、2 右半分
    pub number: usize, // 仕上がりの表示用ページ番号
}
impl Leaf {
    fn whole(page: usize) -> Self {
        Self {
            page,
            part: 0,
            number: page,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub opts: Settings,
    pub binding: Binding,
    pub paper: Size,
    pub finished: String,
    pub count: usize,
    pub sheets: usize,
    pub blanks: usize,
    pub faces: Vec<Vec<usize>>,
    pub openings: Vec<Vec<Leaf>>,
    pub placements: Vec<Placement>,
}

fn pages(range: &str, total: usize) -> Result<Vec<usize>> {
    ensure!(
        (1..=10000).contains(&total),
        "対応ページ数は1～10,000ページです。"
    );
    if range.trim().is_empty() {
        return Ok((1..=total).collect());
    }
    let spec = range
        .nfkc()
        .collect::<String>()
        .replace(['，', '、'], ",")
        .replace(['〜', '~', '−', '–', 'ー'], "-");
    let parse = |s: &str| -> Result<usize> {
        let n = s
            .trim()
            .parse::<usize>()
            .context("ページ範囲は「1-3,5」のように入力してください。")?;
        ensure!(
            (1..=total).contains(&n),
            "ページは1～{total}の範囲で指定してください。"
        );
        Ok(n)
    };
    let mut list = Vec::new();
    let mut seen = HashSet::new();
    for item in spec.split(',') {
        let (start, end) = item.split_once('-').unwrap_or((item, item));
        let (first, last) = (parse(start)?, parse(end)?);
        ensure!(
            first <= last,
            "ページ範囲は小さい番号から指定してください。"
        );
        for n in first..=last {
            ensure!(seen.insert(n), "{n} ページが重複しています。");
            list.push(n);
        }
    }
    Ok(list)
}

// 4の倍数の冊子で、外側から数えた印刷面の左右に来る論理インデックス。
fn pair(n: usize, side: usize, right: bool) -> [usize; 2] {
    let mut slots = [n - 1 - side, side];
    if (side % 2 == 1) ^ right {
        slots.swap(0, 1);
    }
    slots
}

fn openings(leaves: &[Leaf], binding: Binding) -> Vec<Vec<Leaf>> {
    if binding == Binding::None {
        return leaves.iter().map(|p| vec![*p]).collect();
    }
    let mut views = vec![vec![leaves[0]]];
    for inner in leaves[1..].chunks(2) {
        let mut view = inner.to_owned();
        if binding == Binding::Right {
            view.reverse();
        }
        views.push(view);
    }
    views
}

impl Plan {
    pub fn new(sizes: &[Size], opts: Settings) -> Result<Self> {
        ensure!(
            (1..=99).contains(&opts.copies),
            "部数は1～99で指定してください。"
        );
        ensure!(opts.margin <= 25, "余白は0～25 mmで指定してください。");
        let selected = pages(&opts.range, sizes.len())?;
        let first = sizes[selected[0] - 1];
        let booklet = opts.mode == Mode::Booklet;
        let landscape = booklet
            || match opts.orientation {
                Orientation::Portrait => false,
                Orientation::Landscape => true,
                Orientation::Auto => first.w > first.h,
            };
        if opts.imposed {
            ensure!(
                opts.mode == Mode::Short
                    && landscape
                    && selected.len() % 2 == 0
                    && selected.iter().all(|n| sizes[n - 1].w > sizes[n - 1].h)
                    && selected.iter().copied().eq(1..=sizes.len()),
                "面付け済みの設定には、横向きで偶数ページの原稿全体を両面・短辺とじで指定してください。"
            );
        }
        let binding = if booklet || opts.imposed {
            if opts.right {
                Binding::Right
            } else {
                Binding::Left
            }
        } else if opts.mode == Mode::Single {
            Binding::None
        } else if (opts.mode == Mode::Long) ^ landscape {
            Binding::Left
        } else {
            Binding::Top
        };
        let paper = if landscape { A4_LANDSCAPE } else { A4_PORTRAIT };
        let slot_w = if booklet { paper.w / 2. } else { paper.w };
        let margin = f64::from(opts.margin);
        let placements = sizes
            .iter()
            .map(|size| {
                let mut zoom =
                    ((slot_w - 2. * margin) / size.w).min((paper.h - 2. * margin) / size.h);
                if opts.scale == Scale::Shrink {
                    zoom = zoom.min(1.);
                }
                let (w, h) = (size.w * zoom, size.h * zoom);
                Placement {
                    x: (slot_w - w) / 2.,
                    y: (paper.h - h) / 2.,
                    w,
                    h,
                }
            })
            .collect();
        let count = selected.len();
        let blanks = if booklet {
            count.next_multiple_of(4) - count
        } else {
            0
        };
        let mut leaves: Vec<_> = selected.iter().copied().map(Leaf::whole).collect();
        let faces: Vec<Vec<usize>> = if booklet {
            leaves.resize(count + blanks, Leaf::whole(0));
            (0..leaves.len() / 2)
                .map(|i| {
                    pair(leaves.len(), i, opts.right)
                        .map(|index| leaves[index].page)
                        .to_vec()
                })
                .collect()
        } else {
            if opts.imposed {
                leaves.resize(count * 2, Leaf::whole(0));
                for (side, page) in selected.iter().enumerate() {
                    for (half, index) in pair(count * 2, side, opts.right).iter().enumerate() {
                        leaves[*index] = Leaf {
                            page: *page,
                            part: (half + 1) as u8,
                            number: index + 1,
                        };
                    }
                }
            }
            selected.iter().map(|n| vec![*n]).collect()
        };
        let openings = openings(&leaves, binding);
        let sheets = if opts.mode == Mode::Single {
            faces.len()
        } else {
            faces.len().div_ceil(2)
        };
        let finished = if booklet || opts.imposed { "A5" } else { "A4" }.to_owned();
        Ok(Self {
            opts,
            binding,
            paper,
            finished,
            count,
            sheets,
            blanks,
            faces,
            openings,
            placements,
        })
    }
    pub fn summary(&self) -> String {
        let mode = match self.opts.mode {
            Mode::Single => "片面",
            Mode::Long => "両面・長辺とじ",
            Mode::Short if self.opts.imposed => "面付け済み・両面短辺とじ",
            Mode::Short => "両面・短辺とじ",
            Mode::Booklet if self.opts.right => "小冊子・右とじ（両面短辺とじ）",
            Mode::Booklet => "小冊子・左とじ（両面短辺とじ）",
        };
        let orient = if self.paper.w > self.paper.h {
            "横"
        } else {
            "縦"
        };
        let extra = if self.blanks > 0 {
            format!("・白紙 {} ページ追加", self.blanks)
        } else {
            String::new()
        };
        let range = if self.opts.range.trim().is_empty() {
            "すべて"
        } else {
            self.opts.range.trim()
        };
        let ink = if self.opts.color {
            "カラー"
        } else {
            "白黒（グレースケール）"
        };
        format!(
            "{mode}　A4 {orient}　{ink}\n対象　{range}（{} ページ{extra}）\n{} 部　計 {} 枚",
            self.count,
            self.opts.copies,
            self.sheets * self.opts.copies as usize
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A4: Size = Size { w: 210., h: 297. };
    #[test]
    fn default_gray_and_color_keep_the_same_imposition() {
        let gray = Plan::new(&[A4; 8], Settings::default()).unwrap();
        assert!(!gray.opts.color && gray.summary().contains("白黒（グレースケール）"));
        let color = Plan::new(
            &[A4; 8],
            Settings {
                color: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(color.summary().contains("カラー"));
        assert_eq!(gray.faces, color.faces);
        assert_eq!(gray.paper, color.paper);
        let old: Settings = serde_json::from_str(r#"{"mode":"booklet"}"#).unwrap();
        assert!(!old.color && !old.right);
    }

    #[test]
    fn check_book() {
        let p = Plan::new(&[A4; 8], Settings::default()).unwrap();
        assert_eq!(p.faces, [[8, 1], [2, 7], [6, 3], [4, 5]]);
        assert_eq!(p.sheets, 2);
        assert_eq!(
            p.openings[2].iter().map(|p| p.page).collect::<Vec<_>>(),
            [4, 5]
        );
        assert_eq!(p.paper, A4_LANDSCAPE);
        assert_eq!(p.finished, "A5");
        assert!(p.summary().contains("A4 横"));
        assert_eq!(p.placements[4].x, 5.);
        let r = Plan::new(
            &[A4; 6],
            Settings {
                right: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(r.faces, [[1, 0], [0, 2], [3, 6], [5, 4]]);
        assert_eq!(r.blanks, 2);
        assert_eq!(r.openings[1][0].page, 3);
    }
    #[test]
    fn fixed_a4_ignores_old_size_choices_and_scales_large_originals() {
        let source = Size { w: 297., h: 420. };
        for mode in [Mode::Single, Mode::Long, Mode::Short, Mode::Booklet] {
            let mut opts: Settings = serde_json::from_str(r#"{"paper":"A3"}"#).unwrap();
            opts.mode = mode;
            let p = Plan::new(&[source; 4], opts).unwrap();
            let folded = mode == Mode::Booklet;
            assert_eq!(p.paper, if folded { A4_LANDSCAPE } else { A4_PORTRAIT });
            assert_eq!(p.finished, if folded { "A5" } else { "A4" });
            assert!(p.summary().contains("A4 "));
            assert!(
                serde_json::to_value(&p.opts)
                    .unwrap()
                    .get("paper")
                    .is_none()
            );
            let slot = if folded { p.paper.w / 2. } else { p.paper.w };
            for b in &p.placements {
                assert!(b.x >= 4.99 && b.y >= 4.99);
                assert!(b.x + b.w <= slot - 4.99 && b.y + b.h <= p.paper.h - 4.99);
                assert!((b.w / b.h - source.w / source.h).abs() < 1e-6);
            }
        }
    }
    #[test]
    fn odd_even_and_supplement() {
        for n in 1..=250 {
            for right in [false, true] {
                let a = Plan::new(
                    &vec![A4; n],
                    Settings {
                        right,
                        ..Default::default()
                    },
                )
                .unwrap();
                let mut pages = a
                    .faces
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|p| *p != 0)
                    .collect::<Vec<_>>();
                pages.sort();
                assert_eq!(pages, (1..=n).collect::<Vec<_>>());
                assert_eq!(a.sheets, n.div_ceil(4));
                let sheet = Size { w: 420., h: 297. };
                let b = Plan::new(
                    &vec![sheet; a.faces.len()],
                    Settings {
                        mode: Mode::Short,
                        imposed: true,
                        right,
                        ..Default::default()
                    },
                )
                .unwrap();
                for (aa, bb) in a.openings.iter().flatten().zip(b.openings.iter().flatten()) {
                    assert_eq!(aa.page, a.faces[bb.page - 1][bb.part as usize - 1]);
                }
            }
        }
    }
    #[test]
    fn range_and_sides() {
        assert_eq!(pages("１－３、 7", 9).unwrap(), [1, 2, 3, 7]);
        for bad in ["3,", "1-4,4", "3-2", "1--3", "3,0", "4-7"] {
            assert!(pages(bad, 6).is_err());
        }
        for (mode, orientation, direction, sheets) in [
            (Mode::Single, Orientation::Portrait, Binding::None, 3),
            (Mode::Long, Orientation::Auto, Binding::Left, 2),
            (Mode::Long, Orientation::Landscape, Binding::Top, 2),
            (Mode::Short, Orientation::Auto, Binding::Top, 2),
            (Mode::Short, Orientation::Landscape, Binding::Left, 2),
        ] {
            let p = Plan::new(
                &[A4; 5],
                Settings {
                    mode,
                    orientation,
                    range: "2,4-5".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!((p.binding, p.sheets), (direction, sheets));
            assert_eq!(p.faces, [[2], [4], [5]]);
        }
    }
    #[test]
    fn reject_bad_settings() {
        assert!(Plan::new(&[], Settings::default()).is_err());
        for opts in [
            Settings {
                copies: 0,
                ..Default::default()
            },
            Settings {
                margin: 99,
                ..Default::default()
            },
            Settings {
                imposed: true,
                ..Default::default()
            },
        ] {
            assert!(Plan::new(&[A4; 3], opts).is_err());
        }
    }
}
