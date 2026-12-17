//! Godot Controls exported with their final layout and theme
//! (`tools/godot/export_ui.gd`), drawn the way Godot draws them. A screen
//! is a list of [`Item`]s in tree (draw) order; the game keeps the live
//! state (hover, values, toggles) in [`State`].

use super::{
    draw_stylebox, label_origin, texture_rect, texture_rect_centered, texture_tiled, HAlign,
    StyleBox, VAlign,
};
use crate::color::Color;
use crate::geom::{v2, Rect, Vec2, Xform};
use crate::gfx::{DrawList, Texture};
use crate::math;
use crate::mem::FixedVec;
use crate::text::{wrap, Font, Line};

/// Button style/color slots, in this order.
pub const NORMAL: usize = 0;
pub const HOVER: usize = 1;
pub const PRESSED: usize = 2;
pub const DISABLED: usize = 3;
pub const HOVER_PRESSED: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct LabelData<'a> {
    pub text: &'a str,
    pub font: &'a Font<'a>,
    pub color: Color,
    pub h: HAlign,
    pub v: VAlign,
    pub wrap: bool,
    pub line_spacing: f32,
    pub style: Option<StyleBox>,
    /// Godot outline_size (0: none) and font_outline_color.
    pub outline: f32,
    pub outline_color: Color,
}

#[derive(Clone, Copy, Debug)]
pub struct ButtonData<'a> {
    pub text: &'a str,
    pub font: Option<&'a Font<'a>>,
    pub icon: Option<&'a Texture<'a>>,
    pub styles: [Option<StyleBox>; 5],
    pub font_colors: [Color; 5],
    pub icon_colors: [Color; 5],
    pub align: HAlign,
    pub h_sep: f32,
    pub disabled: bool,
    pub toggle: bool,
    pub pressed: bool,
    /// CheckBox icons: checked, unchecked.
    pub check: Option<[&'a Texture<'a>; 2]>,
    /// OptionButton entries and arrow.
    pub options: &'a [&'a str],
    pub selected: i32,
    pub arrow: Option<&'a Texture<'a>>,
    pub arrow_margin: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct SliderData<'a> {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub slider: StyleBox,
    pub area: StyleBox,
    pub area_highlight: StyleBox,
    pub grabber: Option<&'a Texture<'a>>,
    pub grabber_highlight: Option<&'a Texture<'a>>,
    pub grabber_offset: f32,
}

#[derive(Clone, Copy, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Widget<'a> {
    Group,
    Panel(StyleBox),
    Color(Color),
    Label(LabelData<'a>),
    Button(ButtonData<'a>),
    Slider(SliderData<'a>),
    /// Texture, Godot stretch mode.
    Texture(&'a Texture<'a>, u8),
    /// ProgressBar: background, fill, value 0..1 (State.value overrides).
    Progress(StyleBox, StyleBox, f32),
}

#[derive(Clone, Copy, Debug)]
pub struct Item<'a> {
    /// Node path below the screen root ("Content/Panel/Rows/...").
    pub path: &'a str,
    pub rect: Rect,
    /// Godot's rotation/scale of the control, applied around `rect` (the
    /// identity for almost everything).
    pub xform: Xform,
    pub modulate: Color,
    /// Receives the mouse (Godot mouse_filter != IGNORE and interactive).
    pub widget: Widget<'a>,
}

impl<'a> Item<'a> {
    /// The last path component (the node name).
    pub fn name(&self) -> &'a str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }
    pub fn is_interactive(&self) -> bool {
        match self.widget {
            Widget::Button(b) => !b.disabled,
            Widget::Slider(_) => true,
            _ => false,
        }
    }
}

/// Live state of one item (indexes match the screen's item list).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    pub hover: bool,
    pub held: bool,
    /// Toggle / checkbox state.
    pub on: bool,
    pub value: f32,
    pub selected: i32,
}

impl State {
    pub fn from_item(item: &Item) -> State {
        match item.widget {
            Widget::Button(b) => State {
                on: b.pressed,
                selected: b.selected,
                ..State::default()
            },
            Widget::Slider(s) => State {
                value: s.value,
                ..State::default()
            },
            _ => State::default(),
        }
    }
}

/// Godot Range: value from a pointer x over a horizontal slider.
pub fn slider_value(item: &Item, x: f32) -> Option<f32> {
    let Widget::Slider(s) = item.widget else {
        return None;
    };
    let gw = s.grabber.map(|g| g.w as f32).unwrap_or(0.0);
    let area = item.rect.size.x - gw;
    let ratio = math::saturate((x - item.rect.pos.x - gw * 0.5) / math::max(area, 1.0));
    let mut v = s.min + ratio * (s.max - s.min);
    if s.step > 0.0 {
        v = s.min + math::round((v - s.min) / s.step) * s.step;
    }
    Some(math::clamp(v, s.min, s.max))
}

fn pick<T: Copy>(slots: &[T; 5], i: usize) -> T {
    slots[i]
}

/// Godot's font outline, drawn as copies of the text around it (behind
/// the text). `size` is Godot's outline_size.
pub fn outline<'d>(
    dl: &mut DrawList<'d>,
    font: &'d Font<'d>,
    o: Vec2,
    text: &str,
    size: f32,
    color: Color,
    xf: Xform,
) {
    if size <= 0.0 || color.a <= 0.0 {
        return;
    }
    let r = size * 0.5;
    // Copies overlap: spread the alpha so the ring keeps Godot's opacity.
    let c = color.with_alpha(1.0 - math::pow(1.0 - color.a, 0.25));
    const D: f32 = core::f32::consts::FRAC_1_SQRT_2;
    const DIRS: [(f32, f32); 8] = [
        (1.0, 0.0),
        (D, D),
        (0.0, 1.0),
        (-D, D),
        (-1.0, 0.0),
        (-D, -D),
        (0.0, -1.0),
        (D, -D),
    ];
    for (dx, dy) in DIRS {
        font.draw_ex(dl, o + v2(dx * r, dy * r), text, c, xf, 0.0);
    }
}

/// Draws one item with its live state. `xf` places the item (motion,
/// screen transitions); `alpha` multiplies every color.
pub fn draw_item<'d>(
    dl: &mut DrawList<'d>,
    item: &Item<'d>,
    st: &State,
    text_override: Option<&str>,
    xf: Xform,
    alpha: f32,
) {
    let m = item.modulate.with_alpha(item.modulate.a * alpha);
    let tint = |c: Color| c.modulate(m);
    let r = item.rect;
    let xf = xf * item.xform;
    match item.widget {
        Widget::Group => {}
        Widget::Panel(sb) => draw_stylebox(dl, &sb, r, xf, m),
        Widget::Progress(bg, fill, _) => {
            draw_stylebox(dl, &bg, r, xf, m);
            let v = math::saturate(st.value);
            if v > 0.0 {
                draw_stylebox(
                    dl,
                    &fill,
                    Rect {
                        pos: r.pos,
                        size: v2(r.size.x * v, r.size.y),
                    },
                    xf,
                    m,
                );
            }
        }
        Widget::Color(c) => {
            let p = [
                r.pos,
                v2(r.end().x, r.pos.y),
                r.end(),
                v2(r.pos.x, r.end().y),
            ]
            .map(|q| xf.xform(q));
            dl.poly(&p, tint(c), false);
        }
        Widget::Texture(t, stretch) => match stretch {
            1 => texture_tiled(dl, t, r, xf, m),
            4 | 5 => texture_rect_centered(dl, t, r, xf, m),
            _ => texture_rect(dl, t, r, xf, m),
        },
        Widget::Label(l) => {
            if let Some(sb) = l.style {
                draw_stylebox(dl, &sb, r, xf, m);
            }
            let content = l.style.map(|s| s.content_rect(r)).unwrap_or(r);
            let text = text_override.unwrap_or(l.text);
            if l.wrap {
                let mut lines: FixedVec<Line, 16> = FixedVec::new();
                let _ = wrap(l.font, text, content.size.x, &mut lines);
                let step = l.font.height() + l.line_spacing;
                let total = step * lines.len() as f32 - l.line_spacing;
                let mut y = match l.v {
                    VAlign::Top => content.pos.y,
                    VAlign::Center => content.pos.y + math::floor((content.size.y - total) * 0.5),
                    VAlign::Bottom => content.pos.y + content.size.y - total,
                };
                for line in lines.iter() {
                    let s = &text[line.start..line.end];
                    let o = label_origin(
                        l.font,
                        Rect {
                            pos: v2(content.pos.x, y),
                            size: v2(content.size.x, l.font.height()),
                        },
                        s,
                        l.h,
                        VAlign::Top,
                    );
                    outline(dl, l.font, o, s, l.outline, tint(l.outline_color), xf);
                    l.font.draw_ex(dl, o, s, tint(l.color), xf, 0.0);
                    y += step;
                }
            } else {
                let o = label_origin(l.font, content, text, l.h, l.v);
                outline(dl, l.font, o, text, l.outline, tint(l.outline_color), xf);
                l.font.draw_ex(dl, o, text, tint(l.color), xf, 0.0);
            }
        }
        Widget::Button(b) => {
            let pressed = st.held || (b.toggle && st.on && b.check.is_none());
            let slot = if b.disabled {
                DISABLED
            } else if pressed && st.hover {
                HOVER_PRESSED
            } else if pressed {
                PRESSED
            } else if st.hover {
                HOVER
            } else {
                NORMAL
            };
            let style = pick(&b.styles, slot).or(b.styles[NORMAL]);
            if let Some(sb) = style {
                draw_stylebox(dl, &sb, r, xf, m);
            }
            let content = style.map(|s| s.content_rect(r)).unwrap_or(r);
            let mut x = content.pos.x;
            let mut right = content.pos.x + content.size.x;
            if let Some([on, off]) = b.check {
                let icon = if st.on { on } else { off };
                let y = r.pos.y + math::floor((r.size.y - icon.h as f32) * 0.5);
                dl.image(
                    icon,
                    icon.full(),
                    xf * Xform::translation(v2(x, y)),
                    icon.size(),
                    m,
                );
                x += icon.w as f32 + b.h_sep;
            }
            if let Some(icon) = b.icon {
                let y = content.pos.y + math::floor((content.size.y - icon.h as f32) * 0.5);
                dl.image(
                    icon,
                    icon.full(),
                    xf * Xform::translation(v2(x, y)),
                    icon.size(),
                    tint(pick(&b.icon_colors, slot)),
                );
                x += icon.w as f32 + b.h_sep;
            }
            if let Some(arrow) = b.arrow {
                let ax = r.pos.x + r.size.x - arrow.w as f32 - b.arrow_margin;
                let ay = r.pos.y + math::floor((r.size.y - arrow.h as f32) * 0.5);
                dl.image(
                    arrow,
                    arrow.full(),
                    xf * Xform::translation(v2(ax, ay)),
                    arrow.size(),
                    tint(pick(&b.font_colors, slot)),
                );
                right = ax - b.h_sep;
            }
            let text = if !b.options.is_empty() && st.selected >= 0 {
                b.options.get(st.selected as usize).copied().unwrap_or("")
            } else {
                text_override.unwrap_or(b.text)
            };
            if let (Some(font), false) = (b.font, text.is_empty()) {
                let area = Rect {
                    pos: v2(x, content.pos.y),
                    size: v2(math::max(right - x, 0.0), content.size.y),
                };
                let o = label_origin(font, area, text, b.align, VAlign::Center);
                font.draw_ex(dl, o, text, tint(pick(&b.font_colors, slot)), xf, 0.0);
            }
        }
        Widget::Slider(s) => {
            let thick = s.slider.min_size().y;
            let y = r.pos.y + math::floor((r.size.y - thick) * 0.5);
            draw_stylebox(
                dl,
                &s.slider,
                Rect {
                    pos: v2(r.pos.x, y),
                    size: v2(r.size.x, thick),
                },
                xf,
                m,
            );
            let gw = s.grabber.map(|g| g.w as f32).unwrap_or(0.0);
            let area = r.size.x - gw;
            let ratio = if s.max > s.min {
                math::saturate((st.value - s.min) / (s.max - s.min))
            } else {
                0.0
            };
            let fill = if st.hover || st.held {
                s.area_highlight
            } else {
                s.area
            };
            draw_stylebox(
                dl,
                &fill,
                Rect {
                    pos: v2(r.pos.x, y),
                    size: v2(area * ratio + gw * 0.5, thick),
                },
                xf,
                m,
            );
            let g = if st.hover || st.held {
                s.grabber_highlight.or(s.grabber)
            } else {
                s.grabber
            };
            if let Some(g) = g {
                let gy = r.pos.y + math::floor((r.size.y - g.h as f32) * 0.5) + s.grabber_offset;
                dl.image(
                    g,
                    g.full(),
                    xf * Xform::translation(v2(r.pos.x + math::floor(ratio * area), gy)),
                    g.size(),
                    m,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    static GRAB: [u8; 16 * 16 * 4] = [255; 16 * 16 * 4];
    static GRABBER: Texture = Texture::new(16, 16, crate::gfx::Format::Rgba8Premul, &GRAB);

    fn slider() -> Item<'static> {
        let sb = StyleBox {
            content: [0.0, 3.0, 0.0, 3.0],
            ..StyleBox::DEFAULT
        };
        Item {
            path: "Pages/Fov",
            rect: rect(100.0, 0.0, 216.0, 18.0),
            xform: crate::geom::Xform::IDENTITY,
            modulate: Color::WHITE,
            widget: Widget::Slider(SliderData {
                value: 80.0,
                min: 60.0,
                max: 110.0,
                step: 1.0,
                slider: sb,
                area: sb,
                area_highlight: sb,
                grabber: Some(&GRABBER),
                grabber_highlight: None,
                grabber_offset: 0.0,
            }),
        }
    }

    #[test]
    fn slider_maps_pointer_to_stepped_values() {
        let s = slider();
        assert_eq!(slider_value(&s, 100.0), Some(60.0), "left end");
        assert_eq!(slider_value(&s, 400.0), Some(110.0), "past the right end");
        assert_eq!(
            slider_value(&s, 100.0 + 8.0 + 100.0),
            Some(85.0),
            "middle, rounded to the step"
        );
        assert_eq!(s.name(), "Fov");
        assert!(s.is_interactive());
        assert_eq!(State::from_item(&s).value, 80.0);
    }
}
