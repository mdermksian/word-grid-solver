// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

use ab_glyph::{Font as _, FontRef, ScaleFont, point};
use bevy::{
    asset::RenderAssetUsages,
    input::mouse::{MouseScrollUnit, MouseWheel},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::{ComputedUiRenderTargetInfo, RelativeCursorPosition},
};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};
use word_grid_game_core::{MatchPhase, SubmissionError};

use crate::{
    handwriting::{Handwriting, HandwritingStyle, StrokeFont},
    hud::InputDraft,
    match_plugin::{ActiveMatch, LOCAL_PLAYER, MatchNotice, RejectedWord},
};

// Rasterize at twice the UI size so thin pencil lines survive display scaling.
const SCALE: f32 = 2.;
const WIDTH: f32 = 284.;
const MIN_HEIGHT: f32 = 410.;
const INSET_VW: f32 = 2.;
const SLIDE_SECONDS: f32 = 0.18;
const PITCH: f32 = 31.;
const FIRST: f32 = 73.;
const LEFT: f32 = 40.;
const COLUMN: f32 = 226.;
const POINTS: f32 = 236.;
const INK: [u8; 3] = [56, 59, 66];
const BLUE: [u8; 3] = [38, 63, 117];
const RED: [u8; 3] = [183, 71, 71];
const RULE: [u8; 3] = [184, 207, 220];

#[derive(Resource)]
pub(super) struct SheetFonts {
    pen: StrokeFont,
    print: FontRef<'static>,
}

impl Default for SheetFonts {
    fn default() -> Self {
        Self {
            pen: StrokeFont::from_svg(include_str!("../../../assets/fonts/EMSNeato.svg"))
                .expect("valid EMS Neato"),
            print: FontRef::try_from_slice(include_bytes!(
                "../../../assets/fonts/Figtree-VariableFont_wght.ttf"
            ))
            .expect("valid Figtree"),
        }
    }
}

impl SheetFonts {
    fn writing(&self, text: &str, animate: bool) -> Handwriting {
        let mut ink = Handwriting::new(
            self.pen.clone(),
            HandwritingStyle {
                font_size: 21.,
                stroke_width: 1.4,
                ems_per_second: 32.,
            },
        );
        ink.set_text(text, animate);
        ink
    }
}

struct Entry {
    word: Handwriting,
    points: Handwriting,
    canceled: bool,
}

enum Correction {
    Highlight(usize),
    Shake(Handwriting),
    Strike(Handwriting),
}

#[derive(Component)]
pub(super) struct ScoreSheet {
    paper: Pixmap,
    round: usize,
    rows: usize,
    hidden: bool,
    entries: Vec<Entry>,
    draft: Handwriting,
    label: Handwriting,
    total: Handwriting,
    first: usize,
    scroll: f32,
    correction: Option<Correction>,
    elapsed: f32,
    closing: bool,
    slide: f32,
    dirty: bool,
}

impl ScoreSheet {
    pub(super) fn bundle(fonts: &SheetFonts, images: &Assets<Image>) -> impl Bundle {
        (
            Node {
                position_type: PositionType::Absolute,
                left: Val::Vw(INSET_VW),
                top: Val::Percent(50.),
                // Leave clearance for the nearest dice, whose projected size tracks viewport height.
                right: Val::Percent(50.),
                margin: UiRect::right(Val::Vh(39.)),
                min_width: Val::VMin(19.),
                max_width: Val::Vh(52.),
                height: Val::Vh(75.),
                ..default()
            },
            UiTransform::from_translation(Val2::percent(0., -50.)),
            BoxShadow::new(
                Color::srgba(0.05, 0.025, 0.01, 0.5),
                Val::Px(7.),
                Val::Px(12.),
                Val::Px(-2.),
                Val::Px(18.),
            ),
            ImageNode::new(images.reserve_handle()),
            RelativeCursorPosition::default(),
            Interaction::default(),
            Self::new(fonts, 1),
        )
    }

    fn new(fonts: &SheetFonts, round: usize) -> Self {
        let rows = row_count(MIN_HEIGHT);
        Self {
            paper: paper(&fonts.print, round, MIN_HEIGHT, rows),
            round,
            rows,
            hidden: false,
            entries: Vec::new(),
            draft: fonts.writing("", false),
            label: fonts.writing("Total", false),
            total: fonts.writing("0", false),
            first: 0,
            scroll: 0.,
            correction: None,
            elapsed: 0.,
            closing: false,
            slide: 1.,
            dirty: true,
        }
    }

    #[cfg(test)]
    pub(super) fn words(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|row| row.word.text())
    }

    #[cfg(test)]
    pub(super) fn draft_text(&self) -> &str {
        self.draft.text()
    }

    fn last_start(&self) -> usize {
        (self.entries.len() + usize::from(!self.closing)).saturating_sub(self.rows)
    }

    fn follow(&mut self) {
        self.first = self.last_start();
        self.scroll = 0.;
        self.correction = None;
        self.dirty = true;
    }

    fn notice(&mut self, event: &MatchNotice, game: &ActiveMatch, fonts: &SheetFonts) {
        match event {
            MatchNotice::RoundStarted => {
                let hidden = self.hidden;
                *self = Self::new(fonts, game.0.completed_rounds().len() + 1);
                self.hidden = hidden;
            }
            MatchNotice::SubmissionAccepted(submission)
                if submission.player_id() == LOCAL_PLAYER =>
            {
                self.entries.push(Entry {
                    word: fonts.writing(submission.word(), false),
                    points: fonts.writing(&submission.base_score().to_string(), true),
                    canceled: false,
                });
                let score = game.0.current_score(LOCAL_PLAYER).unwrap_or_default();
                self.total.set_text(&score.to_string(), false);
                self.follow();
            }
            MatchNotice::RoundFinished(result) => {
                self.closing = true;
                self.elapsed = 0.;
                self.follow();
                if let Some(player) = result.player(LOCAL_PLAYER) {
                    for entry in &mut self.entries {
                        entry.canceled = player
                            .canceled()
                            .iter()
                            .any(|s| s.word() == entry.word.text());
                    }
                    self.label = fonts.writing("Total", true);
                    self.total = fonts.writing(&player.score().to_string(), true);
                }
            }
            _ => {}
        }
    }

    fn reject(&mut self, fonts: &SheetFonts, rejected: &RejectedWord) {
        self.follow();
        self.elapsed = 0.;
        let word = &rejected.word;
        self.correction = match rejected.error {
            SubmissionError::Duplicate => self
                .entries
                .iter()
                .position(|row| row.word.text() == word)
                .map(|index| {
                    if index < self.first {
                        self.first = index;
                    }
                    Correction::Highlight(index)
                }),
            SubmissionError::TooShort { .. } => Some(Correction::Shake(fonts.writing(word, false))),
            _ => Some(Correction::Strike(fonts.writing(word, false))),
        };
    }

    fn tick(&mut self, dt: f32) {
        if self.correction.is_some() || (self.closing && self.elapsed < 0.36) {
            self.elapsed += dt;
            self.dirty = true;
            if self.correction.is_some() && self.elapsed >= 0.38 {
                self.follow();
            }
        }
        if self.closing && self.elapsed >= 0.12 {
            self.dirty |= self.label.is_writing();
            self.label.advance(dt);
        }
        if !self.label.is_writing() {
            self.dirty |= self.total.is_writing();
            self.total.advance(dt);
        }
        self.dirty |= self.draft.is_writing();
        self.draft.advance(dt);
        for entry in &mut self.entries {
            self.dirty |= entry.points.is_writing();
            entry.points.advance(dt);
        }
    }

    fn render(&self) -> Image {
        let mut page = self.paper.clone();
        let ink = paint(INK, 255);
        let blue = paint(BLUE, 255);
        let red = paint(RED, 255);
        let pitch = line_pitch(page.height() as f32 / SCALE, self.rows);
        let baseline = |i: usize| FIRST + pitch * i as f32;
        for (i, row) in self
            .entries
            .iter()
            .skip(self.first)
            .take(self.rows)
            .enumerate()
        {
            let y = baseline(i);
            if matches!(self.correction, Some(Correction::Highlight(index)) if index == self.first + i)
            {
                fill(
                    &mut page,
                    LEFT - 4.,
                    y - 20.,
                    COLUMN - LEFT - 2.,
                    22.,
                    &paint([255, 206, 70], (155. * (1. - self.elapsed / 0.38)) as u8),
                );
            }
            let width = row.word.draw_on(
                &mut page,
                &ink,
                Vec2::new(LEFT, y),
                COLUMN - LEFT - 6.,
                SCALE,
            );
            row.points
                .draw_on(&mut page, &blue, Vec2::new(POINTS, y), 38., SCALE);
            if row.canceled {
                line(
                    &mut page,
                    [LEFT - 2., y - 5., LEFT + width + 2., y - 9.],
                    1.7,
                    &red,
                );
                line(
                    &mut page,
                    [POINTS - 2., y - 5., POINTS + 22., y - 9.],
                    1.7,
                    &red,
                );
            }
        }
        let n = self.entries.len() - self.first;
        if self.closing {
            if n <= self.rows {
                let y = baseline(n.saturating_sub(1)) + 11.;
                let t = (self.elapsed / 0.12).min(1.);
                line(&mut page, [LEFT, y, LEFT + 232. * t, y], 1.7, &blue);
            }
        } else if n < self.rows {
            let y = baseline(n);
            match &self.correction {
                Some(Correction::Strike(word)) | Some(Correction::Shake(word)) => {
                    let strike = matches!(self.correction, Some(Correction::Strike(_)));
                    let alpha = (255. * ((0.38 - self.elapsed) / 0.18).min(1.)) as u8;
                    let offset = if strike {
                        0.
                    } else {
                        4. * (self.elapsed * 68.).sin() * (1. - self.elapsed / 0.38)
                    };
                    let w = word.draw_on(
                        &mut page,
                        &paint(INK, alpha),
                        Vec2::new(LEFT + offset, y),
                        COLUMN - LEFT - 6.,
                        SCALE,
                    );
                    if strike {
                        let t = (self.elapsed / 0.12).min(1.);
                        line(
                            &mut page,
                            [LEFT - 2., y - 5., LEFT - 2. + (w + 4.) * t, y - 5. - 4. * t],
                            1.8,
                            &paint(RED, alpha),
                        );
                    }
                }
                _ => {
                    self.draft.draw_on(
                        &mut page,
                        &ink,
                        Vec2::new(LEFT, y),
                        COLUMN - LEFT - 6.,
                        SCALE,
                    );
                    if self.draft.text().is_empty() {
                        line(&mut page, [LEFT, y - 16., LEFT, y], 1.3, &blue);
                    }
                }
            }
        }
        let footer = page.height() as f32 / SCALE - 18.;
        self.label
            .draw_on(&mut page, &blue, Vec2::new(160., footer), 58., SCALE);
        self.total
            .draw_on(&mut page, &blue, Vec2::new(POINTS, footer), 38., SCALE);
        let size = Extent3d {
            width: page.width(),
            height: page.height(),
            depth_or_array_layers: 1,
        };
        let mut pixels = page.take();
        // Convert the antialiased torn edge from premultiplied to straight alpha.
        for row in pixels.chunks_exact_mut(size.width as usize * 4) {
            for pixel in row[..(26. * SCALE) as usize * 4].as_chunks_mut::<4>().0 {
                let a = pixel[3];
                if a != 0 && a != 255 {
                    for c in &mut pixel[..3] {
                        *c = (*c as u16 * 255 / a as u16) as u8;
                    }
                }
            }
        }
        Image::new(
            size,
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        )
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct SheetEvents<'w, 's> {
    events: MessageReader<'w, 's, MatchNotice>,
    rejected: MessageReader<'w, 's, RejectedWord>,
    wheel: MessageReader<'w, 's, MouseWheel>,
}

pub(super) fn update(
    game: Res<ActiveMatch>,
    input: Res<InputDraft>,
    fonts: Res<SheetFonts>,
    mut messages: SheetEvents,
    mut sheets: Query<(&mut ScoreSheet, &RelativeCursorPosition)>,
) {
    let Ok((mut sheet, cursor)) = sheets.single_mut() else {
        return;
    };
    for event in messages.events.read() {
        sheet.notice(event, &game, &fonts);
    }
    let playing = game.0.phase() == MatchPhase::Playing;
    if input.is_changed() || sheet.dirty {
        let text = if !input.typed.is_empty() {
            input.typed.to_lowercase()
        } else {
            game.0
                .current_round()
                .and_then(|r| r.board().grid().word_for_path(&input.path).ok())
                .unwrap_or_default()
        };
        if sheet.draft.text() != text {
            sheet.draft.set_text(&text, true);
            sheet.follow();
        }
    }
    for error in messages.rejected.read() {
        if playing && !error.word.is_empty() && sheet.draft.text().is_empty() {
            sheet.reject(&fonts, error);
        }
    }
    for event in messages.wheel.read() {
        if sheet.hidden || (!playing && !(sheet.closing && cursor.cursor_over())) {
            continue;
        }
        sheet.scroll -= event.y
            * if event.unit == MouseScrollUnit::Line {
                1.
            } else {
                1. / PITCH
            };
        let steps = sheet.scroll.trunc() as isize;
        sheet.scroll -= steps as f32;
        sheet.first = sheet
            .first
            .saturating_add_signed(steps)
            .min(sheet.last_start());
        sheet.dirty |= steps != 0;
    }
}

type SheetView<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ScoreSheet,
        &'static ImageNode,
        &'static mut UiTransform,
        &'static ComputedNode,
        &'static ComputedUiRenderTargetInfo,
        Ref<'static, Interaction>,
    ),
>;

// The viewport determines the paper's proportions. Add rules instead of stretching the ink.
pub(super) fn present(
    fonts: Res<SheetFonts>,
    time: Res<Time>,
    mut sheets: SheetView,
    mut images: ResMut<Assets<Image>>,
) {
    let Ok((mut sheet, image, mut transform, node, target, interaction)) = sheets.single_mut()
    else {
        return;
    };
    if interaction.is_changed() && *interaction == Interaction::Pressed {
        sheet.hidden = !sheet.hidden;
    }
    let dt = time.delta_secs();
    let direction = if sheet.hidden { 1. } else { -1. };
    sheet.slide = (sheet.slide + direction * dt / SLIDE_SECONDS).clamp(0., 1.);
    let size = node.size() * node.inverse_scale_factor();
    if size.x > 0. && size.y > 0. {
        let height = (WIDTH * size.y / size.x).round().max(MIN_HEIGHT);
        if sheet.paper.height() != (height * SCALE) as u32 {
            let following = sheet.first == sheet.last_start();
            sheet.rows = row_count(height);
            sheet.paper = paper(&fonts.print, sheet.round, height, sheet.rows);
            sheet.first = if following {
                sheet.last_start()
            } else {
                sheet.first.min(sheet.last_start())
            };
            sheet.dirty = true;
        }

        let inset = target.logical_size().x * INSET_VW / 100.;
        let edge = (size.x * 0.08).clamp(22., 32.);
        let t = sheet.slide;
        let offset = (edge - size.x - inset) * t * t * (3. - 2. * t);
        if transform.translation.x != Val::Px(offset) {
            transform.translation.x = Val::Px(offset);
        }
    }
    sheet.tick(dt);
    if sheet.dirty {
        images
            .insert(&image.image, sheet.render())
            .expect("the notebook owns its reserved image handle");
        sheet.dirty = false;
    }
}

fn paint([r, g, b]: [u8; 3], a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(r, g, b, a);
    p
}
fn fill(page: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, p: &Paint) {
    page.fill_rect(
        Rect::from_xywh(x, y, w, h).unwrap(),
        p,
        Transform::from_scale(SCALE, SCALE),
        None,
    );
}
fn line(page: &mut Pixmap, [x, y, u, v]: [f32; 4], width: f32, p: &Paint) {
    let mut path = PathBuilder::new();
    path.move_to(x, y);
    path.line_to(u, v);
    page.stroke_path(
        &path.finish().unwrap(),
        p,
        &Stroke { width, ..default() },
        Transform::from_scale(SCALE, SCALE),
        None,
    );
}

fn row_count(height: f32) -> usize {
    ((height - 100.) / PITCH).floor() as usize
}

// Spread any leftover space across the rules, keeping the last line above the total.
fn line_pitch(height: f32, rows: usize) -> f32 {
    (height - 58. - FIRST) / (rows - 1) as f32
}

fn paper(font: &FontRef, round: usize, height: f32, rows: usize) -> Pixmap {
    let mut page = Pixmap::new((WIDTH * SCALE) as u32, (height * SCALE) as u32).unwrap();
    // Follow the ripped edge down the binding, cutting into each punched slot.
    let mut edge = PathBuilder::new();
    edge.move_to(WIDTH, 0.);
    edge.line_to(7., 0.);
    for i in 0..((height - 1.) / 20.) as usize {
        let y = i as f32 * 20. + 14.;
        let tear = ((i * 13) % 7) as f32;
        edge.line_to(4. + tear, y - 7.);
        edge.line_to(1., y - 4.);
        edge.line_to(7. + tear, y - 2.);
        edge.line_to(3., y - 1.);
        edge.line_to(14., y - 0.5);
        edge.line_to(14., y - 3.);
        edge.quad_to(14., y - 4., 16., y - 4.);
        edge.line_to(21., y - 4.);
        edge.quad_to(23., y - 4., 23., y - 2.);
        edge.line_to(23., y + 2.);
        edge.quad_to(23., y + 4., 21., y + 4.);
        edge.line_to(15., y + 4.);
        edge.line_to(14., y + 1.);
        edge.line_to(2. + tear, y + 3.);
        edge.line_to(5., y + 5.);
        edge.line_to(1. + tear, y + 7.);
    }
    edge.line_to(5., height);
    edge.line_to(WIDTH, height);
    edge.close();
    page.fill_path(
        &edge.finish().unwrap(),
        &paint([248, 244, 232], 255),
        FillRule::Winding,
        Transform::from_scale(SCALE, SCALE),
        None,
    );
    let pitch = line_pitch(height, rows);
    for i in 0..=rows {
        let y = FIRST + (i as f32 - 1.) * pitch + 1.;
        fill(&mut page, 26., y, WIDTH - 26., 0.85, &paint(RULE, 255));
    }
    for x in [31., COLUMN] {
        fill(&mut page, x, 0., 1., height, &paint([221, 164, 164], 255));
    }
    fill(
        &mut page,
        26.,
        height - 47.,
        WIDTH - 26.,
        1.,
        &paint(RULE, 255),
    );
    print(&mut page, font, &format!("ROUND {round}"), LEFT, 31., 23.);
    print(&mut page, font, "PTS", POINTS, 31., 17.);
    page
}

fn print(page: &mut Pixmap, font: &FontRef, text: &str, mut x: f32, y: f32, size: f32) {
    let scaled = font.as_scaled(size * SCALE);
    for c in text.chars() {
        let mut glyph = scaled.scaled_glyph(c);
        glyph.position = point(x * SCALE, y * SCALE);
        x += scaled.h_advance(glyph.id) / SCALE + 1.;
        if let Some(outline) = font.outline_glyph(glyph) {
            let start = outline.px_bounds().min;
            let width = page.width();
            outline.draw(|dx, dy, coverage| {
                let index = ((start.y as u32 + dy) * width + start.x as u32 + dx) as usize;
                let pixel = &mut page.data_mut()[index * 4..index * 4 + 3];
                for (channel, ink) in pixel.iter_mut().zip(BLUE) {
                    *channel = (*channel as f32 * (1. - coverage) + ink as f32 * coverage) as u8;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_fades_and_new_input_can_interrupt_it() {
        let fonts = SheetFonts::default();
        let mut sheet = ScoreSheet::new(&fonts, 1);
        let empty = sheet.render().data.unwrap();
        sheet.reject(
            &fonts,
            &RejectedWord {
                word: "bad".into(),
                error: SubmissionError::NotInDictionary,
            },
        );
        sheet.tick(0.14);
        let rejected = sheet.render().data.unwrap();
        assert!(rejected.as_chunks::<4>().0.iter().any(|p| p[..3] == RED));
        sheet.tick(0.25);
        assert_eq!(sheet.render().data.unwrap(), empty);

        sheet.reject(
            &fonts,
            &RejectedWord {
                word: "a".into(),
                error: SubmissionError::TooShort {
                    actual: 1,
                    minimum: 3,
                },
            },
        );
        assert!(matches!(sheet.correction, Some(Correction::Shake(_))));
        sheet.draft.set_text("b", true);
        sheet.follow();
        sheet.tick(0.05);
        assert!(sheet.correction.is_none());
        assert_ne!(sheet.render().data.unwrap(), empty);
    }

    #[test]
    fn duplicate_temporarily_scrolls_back_then_returns_to_input() {
        let fonts = SheetFonts::default();
        let mut sheet = ScoreSheet::new(&fonts, 1);
        for i in 0..sheet.rows + 3 {
            sheet.entries.push(Entry {
                word: fonts.writing(&format!("word{i}"), false),
                points: fonts.writing("1", false),
                canceled: false,
            });
        }
        sheet.follow();
        assert_eq!(sheet.first, 4);
        sheet.reject(
            &fonts,
            &RejectedWord {
                word: "word0".into(),
                error: SubmissionError::Duplicate,
            },
        );
        assert_eq!(sheet.first, 0);
        assert!(matches!(sheet.correction, Some(Correction::Highlight(0))));
        sheet.tick(0.4);
        assert_eq!(sheet.first, 4);
        assert_eq!(sheet.entries.len(), sheet.rows + 3);
    }

    #[test]
    fn scoring_crosses_out_shared_words_in_place_and_resets_next_round() {
        use rand::SeedableRng;
        use word_grid_game_core::{
            Cube, CubeSet, Dictionary, GameRules, Match, PlayMode, Player, PlayerId, ScoringTable,
        };
        let cubes = ["c", "a", "t", "s"].map(|letter| Cube::new([letter]).unwrap());
        let rules = GameRules::new(
            2,
            3,
            PlayMode::Endless,
            CubeSet::new("test", cubes).unwrap(),
            ScoringTable::standard(),
        )
        .unwrap();
        let other = PlayerId::new(1);
        let mut game = ActiveMatch(
            Match::new(
                rules,
                [
                    Player::new(LOCAL_PLAYER, "Local"),
                    Player::new(other, "Other"),
                ],
            )
            .unwrap(),
        );
        let mut rng = rand::rngs::SmallRng::seed_from_u64(2);
        game.0.start_round(&mut rng).unwrap();
        game.0.begin_round().unwrap();
        let dictionary = Dictionary::from_words(["cat", "cats"]);
        let fonts = SheetFonts::default();
        let mut sheet = ScoreSheet::new(&fonts, 1);
        for word in ["cat", "cats"] {
            let submission = game.0.submit_text(LOCAL_PLAYER, word, &dictionary).unwrap();
            sheet.notice(&MatchNotice::SubmissionAccepted(submission), &game, &fonts);
        }
        assert!(sheet.entries[0].points.is_writing());
        game.0.submit_text(other, "cat", &dictionary).unwrap();
        let result = game.0.finish_round().unwrap();
        sheet.notice(&MatchNotice::RoundFinished(result), &game, &fonts);
        assert!(sheet.words().eq(["cat", "cats"]));
        assert!(sheet.entries[0].canceled && !sheet.entries[1].canceled);
        assert_eq!(sheet.total.text(), "1");
        assert!(sheet.label.is_writing());
        for _ in 0..40 {
            sheet.tick(0.016);
        }
        assert!(!sheet.label.is_writing() && !sheet.total.is_writing());
        assert!(
            sheet
                .render()
                .data
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[..3] == RED)
        );
        sheet.hidden = true;
        game.0.start_round(&mut rng).unwrap();
        sheet.notice(&MatchNotice::RoundStarted, &game, &fonts);
        assert!(sheet.entries.is_empty() && sheet.slide > 0. && sheet.hidden);
        assert_eq!(sheet.total.text(), "0");
        assert_eq!(
            sheet.paper.data(),
            paper(&fonts.print, 2, MIN_HEIGHT, sheet.rows).data()
        );
    }
}
