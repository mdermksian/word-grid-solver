// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

use std::{collections::HashMap, sync::Arc};

use bevy::{
    asset::{AssetEventSystems, RenderAssetUsages},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::UiSystems,
};
use kurbo::{BezPath, PathEl, flatten};
use roxmltree::{Document, Node as XmlNode, ParsingOptions};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke};

/// A shared set of single-character pen paths from an SVG 1.1 font.
#[derive(Clone)]
pub struct StrokeFont(Arc<FontData>);

struct FontData {
    ascent: f32,
    descent: f32,
    glyphs: HashMap<char, Glyph>,
    fallback: Glyph,
}

#[derive(Clone)]
struct Glyph {
    advance: f32,
    length: f32,
    left_edge: f32,
    right_edge: f32,
    strokes: Vec<Vec<Vec2>>,
}

impl StrokeFont {
    /// Reads glyphs whose `d` attributes describe pen centerlines in writing order.
    pub fn from_svg(svg: &str) -> Result<Self, String> {
        let document = Document::parse_with_options(
            svg,
            ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .map_err(|error| error.to_string())?;
        let font = document
            .descendants()
            .find(|node| node.has_tag_name("font"))
            .ok_or("SVG has no font element")?;
        let face = font
            .children()
            .find(|node| node.has_tag_name("font-face"))
            .ok_or("SVG font has no font-face element")?;
        let units = metric(face, "units-per-em", 1000.0)?;
        if units <= 0.0 {
            return Err("units-per-em must be positive".into());
        }
        let ascent = metric(face, "ascent", units * 0.8)? / units;
        let descent = -metric(face, "descent", units * 0.2)?.abs() / units;
        let advance = metric(font, "horiz-adv-x", units)?;

        let mut glyphs = HashMap::new();
        for node in font.children().filter(|node| node.has_tag_name("glyph")) {
            let mut characters = node.attribute("unicode").unwrap_or_default().chars();
            if let (Some(character), None) = (characters.next(), characters.next()) {
                let glyph = Glyph::from_svg(node, units, advance)
                    .map_err(|error| format!("invalid glyph {character:?}: {error}"))?;
                glyphs.entry(character).or_insert(glyph);
            }
        }
        if glyphs.is_empty() {
            return Err("SVG font has no single-character glyphs".into());
        }

        let mut fallback = Glyph {
            advance: advance / units,
            length: 0.0,
            left_edge: 0.0,
            right_edge: advance / units,
            strokes: Vec::new(),
        };
        if let Some(node) = font
            .children()
            .find(|node| node.has_tag_name("missing-glyph"))
        {
            fallback = Glyph::from_svg(node, units, advance)?;
        }
        if fallback.strokes.is_empty()
            && let Some(question_mark) = glyphs.get(&'?')
        {
            fallback = question_mark.clone();
        }

        Ok(Self(Arc::new(FontData {
            ascent,
            descent,
            glyphs,
            fallback,
        })))
    }

    fn glyph(&self, character: char) -> &Glyph {
        self.0.glyphs.get(&character).unwrap_or(&self.0.fallback)
    }
}

fn metric(node: XmlNode, name: &str, fallback: f32) -> Result<f32, String> {
    let Some(value) = node.attribute(name) else {
        return Ok(fallback);
    };
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("invalid {name} value {value:?}"))
}

impl Glyph {
    fn from_svg(node: XmlNode, units: f32, default_advance: f32) -> Result<Self, String> {
        let advance = metric(node, "horiz-adv-x", default_advance)? / units;
        let path = BezPath::from_svg(node.attribute("d").unwrap_or_default())
            .map_err(|error| error.to_string())?;
        if !path.is_finite() {
            return Err("glyph path has non-finite coordinates".into());
        }
        let mut strokes: Vec<Vec<Vec2>> = Vec::new();
        // Preserve pen lifts and flatten curves once, in font units.
        flatten(path, f64::from(units) / 2048.0, |element| match element {
            PathEl::MoveTo(point) => {
                strokes.push(vec![Vec2::new(point.x as f32, point.y as f32) / units])
            }
            PathEl::LineTo(point) => {
                if let Some(stroke) = strokes.last_mut() {
                    stroke.push(Vec2::new(point.x as f32, point.y as f32) / units);
                }
            }
            PathEl::ClosePath => {
                if let Some(stroke) = strokes.last_mut() {
                    stroke.push(stroke[0]);
                }
            }
            _ => unreachable!("flatten only emits moves, lines and closes"),
        });
        strokes.retain(|stroke| stroke.len() > 1);
        let length = strokes
            .iter()
            .flat_map(|stroke| stroke.windows(2))
            .map(|points| points[0].distance(points[1]))
            .sum::<f32>();
        if !length.is_finite() {
            return Err("glyph path has non-finite length".into());
        }
        let (left_edge, right_edge) = strokes
            .iter()
            .flatten()
            .fold((0.0_f32, advance), |(left, right), point| {
                (left.min(point.x), right.max(point.x))
            });
        Ok(Self {
            advance,
            length,
            left_edge,
            right_edge,
            strokes,
        })
    }
}

/// Style for a single-line handwriting node. Sizes are logical UI pixels.
pub struct HandwritingStyle {
    pub font_size: f32,
    pub stroke_width: f32,
    /// Pen travel per second in em units. Zero displays the text immediately.
    pub ems_per_second: f32,
}

struct PlacedGlyph {
    character: char,
    x: f32,
    start: f32,
}

/// Attach to a sized UI node. Set the ink color through its `ImageNode` tint.
#[derive(Component)]
#[require(ImageNode)]
pub struct Handwriting {
    font: StrokeFont,
    style: HandwritingStyle,
    text: String,
    glyphs: Vec<PlacedGlyph>,
    length: f32,
    revealed: f32,
    dirty: bool,
    surface: Option<(UVec2, f32)>,
}

impl Handwriting {
    pub fn new(font: StrokeFont, style: HandwritingStyle) -> Self {
        Self {
            font,
            style,
            text: String::new(),
            glyphs: Vec::new(),
            length: 0.0,
            revealed: 0.0,
            dirty: true,
            surface: None,
        }
    }

    /// Keep the progress of the shared prefix and schedule newly appended strokes.
    /// Pass `false` to display the whole string immediately.
    pub fn set_text(&mut self, text: &str, animate: bool) {
        if text != self.text {
            let shared = self
                .text
                .chars()
                .zip(text.chars())
                .take_while(|(old, new)| old == new)
                .count();
            let shared_end = self
                .glyphs
                .get(shared)
                .map_or(self.length, |glyph| glyph.start);
            self.revealed = self.revealed.min(shared_end);
            self.text.clear();
            self.text.push_str(text);
            self.glyphs.clear();
            self.length = 0.0;
            let mut x = 0.0;
            for character in text.chars() {
                let glyph = self.font.glyph(character);
                self.glyphs.push(PlacedGlyph {
                    character,
                    x,
                    start: self.length,
                });
                x += glyph.advance;
                self.length += glyph.length;
            }
            self.dirty = true;
        }
        if !animate || self.style.ems_per_second <= 0.0 {
            self.reveal(self.length);
        }
    }

    fn reveal(&mut self, distance: f32) {
        if self.revealed != distance {
            self.revealed = distance;
            self.dirty = true;
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn is_writing(&self) -> bool {
        self.revealed < self.length
    }

    pub(crate) fn advance(&mut self, seconds: f32) {
        if self.revealed < self.length {
            self.reveal((self.revealed + self.style.ems_per_second * seconds).min(self.length));
        }
    }

    /// Draw on a shared surface, anchored to a rule. Fit long words to the column.
    pub(crate) fn draw_on(
        &self,
        surface: &mut Pixmap,
        paint: &Paint,
        origin: Vec2,
        max_width: f32,
        scale: f32,
    ) -> f32 {
        let width = self.style.stroke_width / self.style.font_size;
        let (left, right) = self.bounds(false);
        let span = right - left + width;
        let em = self.style.font_size.min(max_width / span);
        let px = em * scale;
        self.stroke(
            surface,
            paint,
            tiny_skia::Transform::from_row(px, 0., 0., -px, origin.x * scale, origin.y * scale),
            left,
        );
        span * em
    }

    fn bounds(&self, visible_only: bool) -> (f32, f32) {
        self.glyphs
            .iter()
            .take_while(|g| !visible_only || g.start < self.revealed)
            .fold((0.0_f32, 0.0_f32), |(left, right), placed| {
                let glyph = self.font.glyph(placed.character);
                (
                    left.min(placed.x + glyph.left_edge),
                    right.max(placed.x + glyph.right_edge),
                )
            })
    }

    fn stroke(
        &self,
        pixmap: &mut Pixmap,
        paint: &Paint,
        transform: tiny_skia::Transform,
        view_left: f32,
    ) {
        let width = self.style.stroke_width / self.style.font_size;
        let mut path = PathBuilder::new();
        for placed in self.glyphs.iter().take_while(|g| g.start < self.revealed) {
            let glyph = self.font.glyph(placed.character);
            let offset = placed.x + width * 0.5 - view_left;
            if offset + glyph.right_edge + width * 0.5 >= 0.0 {
                append_ink(&mut path, glyph, offset, self.revealed - placed.start);
            }
        }
        if let Some(path) = path.finish() {
            pixmap.stroke_path(
                &path,
                paint,
                &Stroke {
                    width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                },
                transform,
                None,
            );
        }
    }

    fn paint(&self, size: UVec2, scale_factor: f32) -> Option<Image> {
        let mut pixmap = Pixmap::new(size.x, size.y)?;
        let em_px = self.style.font_size * scale_factor;
        let width = self.style.stroke_width / self.style.font_size;
        let (left_edge, right_edge) = self.bounds(true);
        let view_left = left_edge.max(right_edge + width - size.x as f32 / em_px);
        let baseline = (size.y as f32 + em_px * (self.font.0.ascent + self.font.0.descent)) * 0.5;

        self.stroke(
            &mut pixmap,
            &Paint::default(),
            tiny_skia::Transform::from_row(em_px, 0., 0., -em_px, 0., baseline),
            view_left,
        );

        // Use straight-alpha white so Bevy can tint the ink with ImageNode::color.
        let mut pixels = pixmap.take();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[..3].fill(255);
        }
        Some(Image::new(
            Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        ))
    }
}

fn append_ink(path: &mut PathBuilder, glyph: &Glyph, offset: f32, mut remaining: f32) {
    for stroke in &glyph.strokes {
        path.move_to(stroke[0].x + offset, stroke[0].y);
        for points in stroke.windows(2) {
            if remaining <= 0.0 {
                return;
            }
            let length = points[0].distance(points[1]);
            let point = if remaining < length {
                points[0].lerp(points[1], remaining / length)
            } else {
                points[1]
            };
            path.line_to(point.x + offset, point.y);
            remaining -= length;
        }
    }
}

/// Updates handwriting nodes in an app with Bevy's UI and image plugins.
pub struct HandwritingPlugin;

impl Plugin for HandwritingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            render_handwriting
                .after(UiSystems::Layout)
                .before(AssetEventSystems),
        );
    }
}

fn render_handwriting(
    time: Res<Time>,
    mut nodes: Query<(&mut Handwriting, &ComputedNode, &mut ImageNode)>,
    mut images: ResMut<Assets<Image>>,
) {
    for (mut handwriting, node, mut image_node) in &mut nodes {
        let size = node.size().round().as_uvec2();
        if size.x == 0 || size.y == 0 {
            continue;
        }
        let scale_factor = node.inverse_scale_factor().recip();
        let surface = Some((size, scale_factor));
        handwriting.advance(time.delta_secs());
        if !handwriting.dirty && handwriting.surface == surface {
            continue;
        }
        let Some(image) = handwriting.paint(size, scale_factor) else {
            continue;
        };
        if handwriting.surface.is_some()
            && let Some(mut current) = images.get_mut(&image_node.image)
        {
            *current = image;
        } else {
            image_node.image = images.add(image);
        }
        handwriting.dirty = false;
        handwriting.surface = surface;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled_font() -> StrokeFont {
        StrokeFont::from_svg(include_str!("../../../assets/fonts/EMSNeato.svg")).unwrap()
    }

    #[test]
    fn loads_bundled_alphabet_and_preserves_pen_lifts() {
        let font = bundled_font();
        for character in ('A'..='Z').chain('a'..='z') {
            assert!(font.0.glyphs[&character].length > 0.0);
        }
        assert_eq!(font.glyph('i').strokes.len(), 2);
        assert_eq!(font.glyph('i').advance, 0.214);
        assert_eq!(font.glyph('o').strokes.len(), 1);
        assert!(font.glyph('f').left_edge < 0.0);
        assert!(font.glyph(' ').strokes.is_empty());
    }

    #[test]
    fn reads_relative_curves_and_inherited_advance() {
        let font = StrokeFont::from_svg(
            r#"<svg><defs><font horiz-adv-x="300"><font-face units-per-em="500"/>
               <glyph unicode="J" d="M 100 400 v -200 q 0 -100 -80 -100"/>
               </font></defs></svg>"#,
        )
        .unwrap();
        let glyph = font.glyph('J');
        assert_eq!(glyph.advance, 0.6);
        assert_eq!(glyph.strokes.len(), 1);
        assert!(glyph.strokes[0].len() > 3);
        assert_eq!(glyph.strokes[0].last(), Some(&Vec2::new(0.04, 0.2)));
    }

    #[test]
    fn paints_partial_ink_and_retains_progress_after_typing_and_deleting() {
        let mut writing = Handwriting::new(
            bundled_font(),
            HandwritingStyle {
                font_size: 28.0,
                stroke_width: 1.75,
                ems_per_second: 5.0,
            },
        );
        let ink_pixels = |writing: &Handwriting| {
            writing
                .paint(UVec2::new(100, 34), 1.0)
                .unwrap()
                .data
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[3] > 0)
                .count()
        };
        writing.set_text("a", true);
        assert_eq!(ink_pixels(&writing), 0);
        writing.advance(0.1);
        let partial_ink = ink_pixels(&writing);
        assert!(partial_ink > 0);
        writing.set_text("at", true);
        assert_eq!(ink_pixels(&writing), partial_ink);
        writing.advance(1.0);
        let completed_ink = ink_pixels(&writing);
        assert!(completed_ink > partial_ink);
        writing.set_text("a", true);
        let single_letter_ink = ink_pixels(&writing);
        assert!(single_letter_ink > partial_ink && single_letter_ink < completed_ink);
        assert_eq!(writing.revealed, writing.length);
        writing.set_text("", true);
        assert_eq!(ink_pixels(&writing), 0);
    }
}
