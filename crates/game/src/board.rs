// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

use std::collections::{HashMap, HashSet};

use ab_glyph::{Font, FontArc, GlyphId, PxScale, ScaleFont, point};
use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::math::Affine2;
use bevy::picking::prelude::*;
use bevy::post_process::dof::{DepthOfField, DepthOfFieldMode};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use rand::seq::IndexedRandom;
use word_grid_game_core::{BoardRoll, CubeSet, GameRules, MatchPhase};

use crate::content::ContentCatalog;
use crate::flow::{RoundScreen, Screen};
use crate::hud::InputDraft;
use crate::match_plugin::{ActiveMatch, GameSet, MatchNotice, PlayerIntent};

const TABLE_SIZE: f32 = 100.0;
const WOOD_TILE_SIZE: f32 = 10.0; // World units per side of a square wood tile.
const DIE_SIZE: f32 = 1.0;
const DIE_SPACING: f32 = 1.25;
const FACE_OFFSET: f32 = DIE_SIZE / 2.0 + 0.003;
const LABEL_IMAGE_SIZE: u32 = 512;
const UNDERLINE_GAP: u32 = 10;
const UNDERLINE_THICKNESS: u32 = 12;
const LABEL_FACE_SIZE: f32 = 1.64;

#[derive(Component)]
struct DieCell(usize);

#[derive(Component)]
struct BoardDie;

#[derive(Component)]
struct RollingDie {
    start: Vec3,
    target: Vec3,
    target_rotation: Quat,
    elapsed: f32,
    delay: f32,
    duration: f32,
    turns: f32,
}

#[derive(Resource, Default)]
struct RollAnimationState {
    active: bool,
    notified: bool,
}

#[derive(SystemParam)]
struct BoardAssets<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    images: ResMut<'w, Assets<Image>>,
}

const HIGHLIGHT_WIDTH_PX: f32 = 5.0;
const HIGHLIGHT_OPACITY: f32 = 0.75;
// One cell is the distance between adjacent die centers. Diagonals take longer.
const HIGHLIGHT_CELLS_PER_SECOND: f32 = 10.0;
const HIGHLIGHT_HOLD_SECONDS: f32 = 0.8;
const HIGHLIGHT_PALETTE: [Color; 10] = [
    Color::srgb_u8(0, 180, 196),  // Teal
    Color::srgb_u8(239, 68, 68),  // Red
    Color::srgb_u8(37, 99, 235),  // Blue
    Color::srgb_u8(245, 125, 22), // Orange
    Color::srgb_u8(147, 51, 234), // Purple
    Color::srgb_u8(5, 150, 105),  // Emerald
    Color::srgb_u8(236, 72, 153), // Pink
    Color::srgb_u8(234, 179, 8),  // Gold
    Color::srgb_u8(79, 70, 229),  // Indigo
    Color::srgb_u8(101, 163, 13), // Lime
];

#[derive(Default, Reflect, GizmoConfigGroup)]
struct WordPathGizmos;

#[derive(Resource, Default)]
struct HighlightState(Vec<WordHighlight>);

struct WordHighlight {
    path: Vec<usize>,
    color: Color,
    elapsed: f32,
}

#[derive(Debug, Clone, Message)]
pub(crate) struct BoardHighlightRequest {
    pub path: Vec<usize>,
}

// Keep a single preview alive across menu navigation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MenuBackdrop;

impl ComputedStates for MenuBackdrop {
    type SourceStates = Screen;
    const ALLOW_SAME_STATE_TRANSITIONS: bool = false;

    fn compute(screen: Screen) -> Option<Self> {
        match screen {
            Screen::Menu | Screen::GameSetup | Screen::SolveBoard => Some(Self),
            Screen::Loading | Screen::Match => None,
        }
    }
}

pub struct BoardPlugin;

impl Plugin for BoardPlugin {
    fn build(&self, app: &mut App) {
        app.insert_gizmo_config(
            WordPathGizmos,
            GizmoConfig {
                line: GizmoLineConfig {
                    width: HIGHLIGHT_WIDTH_PX,
                    joints: GizmoLineJoint::Round(8),
                    ..default()
                },
                ..default()
            },
        )
        .init_resource::<HighlightState>()
        .init_resource::<RollAnimationState>()
        .add_message::<BoardHighlightRequest>()
        .add_computed_state::<MenuBackdrop>()
        .add_systems(OnEnter(MenuBackdrop), setup_backdrop)
        .add_systems(OnEnter(Screen::Match), setup_environment)
        .add_systems(
            OnEnter(RoundScreen::Rolling),
            (clear_board, spawn_board).chain(),
        )
        .add_systems(
            Update,
            animate_roll
                .in_set(GameSet::Presentation)
                .run_if(in_state(RoundScreen::Rolling)),
        )
        .add_systems(
            Update,
            (consume_highlight_requests, animate_highlights)
                .chain()
                .in_set(GameSet::Presentation)
                .run_if(in_state(Screen::Match))
                // Leaving removes the match before the next state transition.
                .run_if(resource_exists::<ActiveMatch>),
        );
    }
}

fn setup_backdrop(mut commands: Commands, catalog: Res<ContentCatalog>, mut assets: BoardAssets) {
    let camera = spawn_environment(
        &mut commands,
        &catalog,
        &mut assets,
        catalog.rules.grid_size(),
        DespawnOnExit(MenuBackdrop),
    );
    // Focus well in front of the dice so the entire scene blurs before UI rendering.
    commands.entity(camera).insert(DepthOfField {
        mode: DepthOfFieldMode::Gaussian,
        focal_distance: 0.4,
        aperture_f_stops: 1.0,
        max_circle_of_confusion_diameter: 80.0,
        ..default()
    });
    let roll = BoardRoll::roll(&catalog.rules, &mut rand::rng());
    spawn_dice(
        &mut commands,
        &catalog,
        &mut assets,
        &catalog.rules,
        &roll,
        DiceMode::Preview,
    );
}

fn setup_environment(
    mut commands: Commands,
    game: Res<ActiveMatch>,
    catalog: Res<ContentCatalog>,
    mut assets: BoardAssets,
) {
    spawn_environment(
        &mut commands,
        &catalog,
        &mut assets,
        game.0.rules().grid_size(),
        DespawnOnExit(Screen::Match),
    );
}

fn spawn_environment(
    commands: &mut Commands,
    catalog: &ContentCatalog,
    assets: &mut BoardAssets,
    grid_size: usize,
    scope: impl Component + Clone,
) -> Entity {
    commands.insert_resource(GlobalAmbientLight::NONE);

    let mut table = Plane3d::default()
        .mesh()
        .size(TABLE_SIZE, TABLE_SIZE)
        .build();
    table
        .generate_tangents()
        .expect("table needs tangents for normal mapping");

    let repeats = TABLE_SIZE / WOOD_TILE_SIZE;
    let table_material = assets.materials.add(StandardMaterial {
        base_color_texture: Some(catalog.table.color.clone()),
        normal_map_texture: Some(catalog.table.normal.clone()),
        metallic_roughness_texture: Some(catalog.table.roughness.clone()),
        metallic: 0.0,
        perceptual_roughness: 1.0,
        uv_transform: Affine2::from_scale(Vec2::splat(repeats)),
        ..default()
    });
    commands.spawn((
        Mesh3d(assets.meshes.add(table)),
        MeshMaterial3d(table_material),
        scope.clone(),
    ));

    commands.spawn((
        DirectionalLight {
            color: Color::srgb(1.0, 0.9, 0.75),
            illuminance: 500.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(-3.0, 8.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
        scope.clone(),
    ));

    let camera_height = (grid_size as f32 * 2.125).max(8.5);
    commands
        .spawn((
            Camera3d::default(),
            catalog.environment.clone(),
            Transform::from_xyz(4.0, camera_height, 0.0)
                .looking_at(Vec3::new(0.0, 0.3, 0.0), Vec3::Y),
            scope,
        ))
        .id()
}

fn clear_board(mut commands: Commands, dice: Query<Entity, With<BoardDie>>) {
    for entity in &dice {
        commands.entity(entity).despawn();
    }
}

fn spawn_board(
    mut commands: Commands,
    catalog: Res<ContentCatalog>,
    game: Res<ActiveMatch>,
    mut assets: BoardAssets,
    mut roll_state: ResMut<RollAnimationState>,
    mut highlight: ResMut<HighlightState>,
) {
    roll_state.active = true;
    roll_state.notified = false;
    highlight.0.clear();

    let board = game
        .0
        .current_round()
        .expect("the initial match has an active round")
        .board();
    spawn_dice(
        &mut commands,
        &catalog,
        &mut assets,
        game.0.rules(),
        board,
        DiceMode::Rolling,
    );
}

enum DiceMode {
    Preview,
    Rolling,
}

fn spawn_dice(
    commands: &mut Commands,
    catalog: &ContentCatalog,
    assets: &mut BoardAssets,
    rules: &GameRules,
    board: &BoardRoll,
    mode: DiceMode,
) {
    let label_mesh = assets
        .meshes
        .add(Rectangle::new(LABEL_FACE_SIZE, LABEL_FACE_SIZE));
    let cube_set = rules.cube_set();
    let label_materials = label_materials(cube_set, &mut assets.images, &mut assets.materials);

    let grid_size = rules.grid_size();
    let positions = grid_positions(grid_size);
    for (position_index, rolled) in board.cubes().iter().enumerate() {
        let cube = &cube_set.cubes()[rolled.cube_index()];
        let physical_faces = cube.faces().len() == face_layouts().len();
        let rotation = if physical_faces {
            orientation_for_top_face(rolled.face_index(), position_index)
        } else {
            Quat::from_rotation_y(position_index as f32 % 4.0 * std::f32::consts::FRAC_PI_2)
        };
        let displayed_labels = displayed_labels(cube.faces(), rolled.face_index());
        let target = positions[position_index] + Vec3::Y * (DIE_SIZE / 2.0);
        let mut die = commands.spawn((
            Name::new(format!("Die {}", position_index + 1)),
            WorldAssetRoot(catalog.cube_scene.clone()),
        ));
        match mode {
            DiceMode::Preview => {
                die.insert((
                    Transform::from_translation(target).with_rotation(rotation),
                    Pickable::IGNORE,
                    DespawnOnExit(MenuBackdrop),
                ));
            }
            DiceMode::Rolling => {
                let column_offset = position_index % grid_size;
                let start = target
                    + Vec3::new(
                        (column_offset as f32 - (grid_size - 1) as f32 / 2.0) * 0.35,
                        3.8 + (position_index % 3) as f32 * 0.35,
                        (position_index / grid_size) as f32 * 0.22 - 0.4,
                    );
                die.insert((
                    BoardDie,
                    DieCell(position_index),
                    Pickable::default(),
                    Transform::from_translation(start),
                    RollingDie {
                        start,
                        target,
                        target_rotation: rotation,
                        elapsed: 0.0,
                        delay: (position_index % grid_size) as f32 * 0.055,
                        duration: 1.15 + (position_index % 3) as f32 * 0.08,
                        turns: 2.0 + (position_index % 4) as f32 * 0.5,
                    },
                    DespawnOnExit(Screen::Match),
                ));

                die.observe(select_die);
            }
        }
        die.with_children(|parent| {
            for (face, label) in face_layouts().into_iter().zip(displayed_labels) {
                parent.spawn((
                    Mesh3d(label_mesh.clone()),
                    MeshMaterial3d(label_materials[label].clone()),
                    Transform::from_translation(face.normal * FACE_OFFSET)
                        .with_rotation(face.rotation()),
                ));
            }
        });
    }
}

fn animate_roll(
    time: Res<Time>,
    mut dice: Query<(&mut Transform, &mut RollingDie)>,
    mut state: ResMut<RollAnimationState>,
    mut intents: MessageWriter<PlayerIntent>,
) {
    if !state.active || state.notified || dice.is_empty() {
        return;
    }
    let mut finished = true;
    for (mut transform, mut rolling) in &mut dice {
        rolling.elapsed += time.delta_secs();
        let progress = ((rolling.elapsed - rolling.delay) / rolling.duration).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - progress).powi(3);
        let bounce = (progress * std::f32::consts::PI).sin() * (1.0 - progress) * 0.7;
        transform.translation = rolling.start.lerp(rolling.target, eased) + Vec3::Y * bounce;
        let remaining_spin = (1.0 - eased) * std::f32::consts::TAU * rolling.turns;
        transform.rotation = rolling.target_rotation
            * Quat::from_euler(
                EulerRot::XYZ,
                remaining_spin,
                remaining_spin * 0.73,
                remaining_spin * 0.41,
            );
        finished &= progress >= 1.0;
    }
    if finished {
        state.notified = true;
        intents.write(PlayerIntent::RollComplete);
    }
}

fn displayed_labels(faces: &[String], selected: usize) -> Vec<&str> {
    if faces.len() == face_layouts().len() {
        return faces.iter().map(String::as_str).collect();
    }
    let mut labels = Vec::with_capacity(face_layouts().len());
    labels.push(faces[selected].as_str());
    labels.extend(
        faces
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != selected)
            .map(|(_, label)| label.as_str())
            .take(face_layouts().len() - 1),
    );
    let available = labels.len();
    while labels.len() < face_layouts().len() {
        labels.push(labels[labels.len() % available]);
    }
    labels
}

fn label_materials(
    cube_set: &CubeSet,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> HashMap<String, Handle<StandardMaterial>> {
    cube_set
        .cubes()
        .iter()
        .flat_map(|cube| cube.faces())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .map(|label| {
            let image = images.add(label_image(&label));
            let material = materials.add(StandardMaterial {
                base_color: Color::BLACK,
                base_color_texture: Some(image),
                alpha_mode: AlphaMode::Blend,
                perceptual_roughness: 0.8,
                ..default()
            });
            (label, material)
        })
        .collect()
}

fn label_image(label: &str) -> Image {
    let font = FontArc::try_from_slice(include_bytes!("../../../assets/fonts/Mukta-Regular.ttf"))
        .expect("Mukta-Regular.ttf must be a valid TrueType font");
    let scale = PxScale::from(if label.chars().count() == 1 {
        380.0
    } else {
        300.0
    });
    let scaled_font = font.as_scaled(scale);
    let glyph_ids: Vec<GlyphId> = label
        .chars()
        .map(|character| font.glyph_id(character))
        .collect();
    let width: f32 = glyph_ids
        .iter()
        .map(|glyph_id| scaled_font.h_advance(*glyph_id))
        .sum();
    let mut pixels = vec![0; (LABEL_IMAGE_SIZE * LABEL_IMAGE_SIZE * 4) as usize];
    let mut x = (LABEL_IMAGE_SIZE as f32 - width) / 2.0;
    let baseline = (LABEL_IMAGE_SIZE as f32 - scaled_font.height()) / 2.0 + scaled_font.ascent();

    for glyph_id in glyph_ids {
        let glyph = glyph_id.with_scale_and_position(scale, point(x, baseline));
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            // Bake the orientation mark into the texture so it turns with the face.
            if matches!(label, "M" | "W" | "N" | "Z") {
                let left = bounds.min.x as u32;
                let right = (bounds.max.x as u32).min(LABEL_IMAGE_SIZE);
                let top = bounds.max.y as u32 + UNDERLINE_GAP;
                for row in top..(top + UNDERLINE_THICKNESS).min(LABEL_IMAGE_SIZE) {
                    for col in left..right {
                        let pixel = ((row * LABEL_IMAGE_SIZE + col) * 4) as usize;
                        pixels[pixel + 3] = 255;
                    }
                }
            }
            outline.draw(|glyph_x, glyph_y, coverage| {
                let image_x = glyph_x as i32 + bounds.min.x as i32;
                let image_y = glyph_y as i32 + bounds.min.y as i32;
                if image_x < 0
                    || image_y < 0
                    || image_x >= LABEL_IMAGE_SIZE as i32
                    || image_y >= LABEL_IMAGE_SIZE as i32
                {
                    return;
                }
                let pixel = ((image_y as u32 * LABEL_IMAGE_SIZE + image_x as u32) * 4) as usize;
                pixels[pixel + 3] = (coverage * 255.0) as u8;
            });
        }
        x += scaled_font.h_advance(glyph_id);
    }

    Image::new(
        Extent3d {
            width: LABEL_IMAGE_SIZE,
            height: LABEL_IMAGE_SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

#[derive(Clone, Copy)]
struct FaceLayout {
    normal: Vec3,
    up: Vec3,
    right: Vec3,
}

impl FaceLayout {
    fn rotation(self) -> Quat {
        Quat::from_mat3(&Mat3::from_cols(self.right, self.up, self.normal))
    }
}

fn face_layouts() -> [FaceLayout; 6] {
    [
        FaceLayout {
            normal: Vec3::Y,
            up: Vec3::NEG_Z,
            right: Vec3::X,
        },
        FaceLayout {
            normal: Vec3::NEG_Y,
            up: Vec3::Z,
            right: Vec3::X,
        },
        FaceLayout {
            normal: Vec3::X,
            up: Vec3::Y,
            right: Vec3::NEG_Z,
        },
        FaceLayout {
            normal: Vec3::NEG_X,
            up: Vec3::Y,
            right: Vec3::Z,
        },
        FaceLayout {
            normal: Vec3::Z,
            up: Vec3::Y,
            right: Vec3::X,
        },
        FaceLayout {
            normal: Vec3::NEG_Z,
            up: Vec3::Y,
            right: Vec3::NEG_X,
        },
    ]
}

pub(crate) fn grid_positions(grid_size: usize) -> Vec<Vec3> {
    let center = (grid_size.saturating_sub(1)) as f32 / 2.0;
    (0..grid_size * grid_size)
        .map(|index| {
            let row = index / grid_size;
            let column = index % grid_size;
            Vec3::new(
                (column as f32 - center) * DIE_SPACING,
                0.0,
                (row as f32 - center) * DIE_SPACING,
            )
        })
        .collect()
}

fn cube_orientations() -> [Quat; 24] {
    let resting_orientations = [
        Quat::IDENTITY,
        Quat::from_rotation_z(std::f32::consts::PI),
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
    ];
    std::array::from_fn(|index| {
        let base = resting_orientations[index / 4];
        let top_normal = base * Vec3::Y;
        Quat::from_axis_angle(top_normal, index as f32 % 4.0 * std::f32::consts::FRAC_PI_2) * base
    })
}

fn orientation_for_top_face(face_index: usize, turn: usize) -> Quat {
    let face = face_layouts()[face_index % face_layouts().len()];
    cube_orientations()
        .into_iter()
        .filter(|rotation| (rotation * face.normal).abs_diff_eq(Vec3::Y, 0.001))
        .nth(turn % 4)
        .expect("each physical cube face has four top orientations")
}

fn select_die(
    event: On<Pointer<Click>>,
    cells: Query<&DieCell>,
    mut input: ResMut<InputDraft>,
    game: Res<ActiveMatch>,
) {
    let Ok(cell) = cells.get(event.entity) else {
        return;
    };
    if game.0.phase() != MatchPhase::Playing || input.path.contains(&cell.0) {
        return;
    }
    let grid = game
        .0
        .current_round()
        .expect("the playing match has an active round")
        .board()
        .grid();
    if let Some(&last) = input.path.last()
        && !grid.neighbors(last).contains(&cell.0)
    {
        return;
    }
    input.path.push(cell.0);
    input.typed.clear();
}

fn consume_highlight_requests(
    mut notices: MessageReader<MatchNotice>,
    mut requests: MessageReader<BoardHighlightRequest>,
    mut highlight: ResMut<HighlightState>,
) {
    for notice in notices.read() {
        if let MatchNotice::SubmissionAccepted(submission) = notice {
            highlight_path(&mut highlight, submission.path());
        }
    }
    for request in requests.read() {
        highlight_path(&mut highlight, &request.path);
    }
}

fn highlight_path(highlight: &mut HighlightState, path: &[usize]) {
    let color = HIGHLIGHT_PALETTE.choose(&mut rand::rng()).unwrap();
    highlight.0.push(WordHighlight {
        path: path.to_vec(),
        color: color.with_alpha(HIGHLIGHT_OPACITY),
        elapsed: 0.0,
    });
}

fn animate_highlights(
    time: Res<Time>,
    game: Res<ActiveMatch>,
    mut highlights: ResMut<HighlightState>,
    mut gizmos: Gizmos<WordPathGizmos>,
    mut points: Local<Vec<Vec3>>,
) {
    if highlights.0.is_empty() {
        return;
    }
    let positions = grid_positions(game.0.rules().grid_size());
    let offset = Vec3::Y * (DIE_SIZE + 0.04);
    highlights.0.retain_mut(|active| {
        active.elapsed += time.delta_secs();
        if !active.trace(&positions, &mut points) {
            return false;
        }
        if points.len() >= 2 {
            gizmos.linestrip(points.iter().map(|point| *point + offset), active.color);
        }
        true
    });
}

impl WordHighlight {
    // Clip the polyline between two moving endpoints. The tail follows the
    // head along the same route after the full ribbon has been held.
    fn trace(&self, positions: &[Vec3], points: &mut Vec<Vec3>) -> bool {
        points.clear();
        let segments = self
            .path
            .windows(2)
            .map(|pair| (positions[pair[0]], positions[pair[1]]));
        let length: f32 = segments.clone().map(|(a, b)| a.distance(b)).sum();
        let speed = HIGHLIGHT_CELLS_PER_SECOND * DIE_SPACING;
        let head = (self.elapsed * speed).min(length);
        let tail = ((self.elapsed - HIGHLIGHT_HOLD_SECONDS) * speed - length).max(0.0);
        if tail >= length {
            return false;
        }

        let mut distance = 0.0;
        for (a, b) in segments {
            let span = a.distance(b);
            let end = distance + span;
            if end > tail && span > 0.0 {
                if points.is_empty() {
                    points.push(a.lerp(b, (tail - distance) / span));
                }
                if head < end {
                    points.push(a.lerp(b, (head - distance) / span));
                    break;
                }
                points.push(b);
                if head == end {
                    break;
                }
            }
            distance = end;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BoardHighlightRequest, DIE_SPACING, HIGHLIGHT_CELLS_PER_SECOND, HIGHLIGHT_HOLD_SECONDS,
        HIGHLIGHT_OPACITY, HIGHLIGHT_PALETTE, HighlightState, LABEL_IMAGE_SIZE,
        consume_highlight_requests, cube_orientations, displayed_labels, face_layouts,
        grid_positions, highlight_path, label_image, orientation_for_top_face,
    };
    use bevy::prelude::*;

    use crate::match_plugin::MatchNotice;

    #[test]
    fn ambiguous_faces_have_a_separate_solid_line_below_the_letter() {
        for label in ["M", "W", "N", "Z", "A", "Qu"] {
            let pixels = label_image(label).data.unwrap();
            let row_width = LABEL_IMAGE_SIZE as usize * 4;
            let ink: Vec<_> = pixels
                .chunks_exact(row_width)
                .map(|row| row[3..].iter().step_by(4).filter(|&&a| a > 0).count())
                .collect();
            let bottom = ink.iter().rposition(|&width| width > 0).unwrap();
            let gap = ink[..bottom].iter().rposition(|&width| width == 0).unwrap();
            if matches!(label, "A" | "Qu") {
                assert!(ink[..gap].iter().all(|&width| width == 0), "{label}");
            } else {
                let width = *ink.iter().max().unwrap();
                assert!(ink[..gap].iter().any(|&w| w > 0), "{label}");
                assert!(ink[gap + 1..=bottom].iter().all(|&w| w == width), "{label}");
            }
        }
    }

    #[test]
    fn grid_positions_are_centered_for_multiple_sizes() {
        for size in [4, 5] {
            let positions = grid_positions(size);
            assert_eq!(positions.len(), size * size);
            assert!(positions.iter().all(|position| position.y == 0.0));
            assert!((positions.iter().map(|position| position.x).sum::<f32>()).abs() < 0.001);
            assert!((positions.iter().map(|position| position.z).sum::<f32>()).abs() < 0.001);
            for (index, position) in positions.iter().enumerate() {
                assert!(!positions[..index].contains(position));
            }
        }
    }

    #[test]
    fn every_face_can_be_authoritatively_oriented_up() {
        for (face_index, face) in face_layouts().into_iter().enumerate() {
            for turn in 0..4 {
                let orientation = orientation_for_top_face(face_index, turn);
                assert!((orientation * face.normal).abs_diff_eq(Vec3::Y, 0.001));
            }
        }
        let orientations = cube_orientations();
        for (index, orientation) in orientations.iter().enumerate() {
            assert!(
                orientations[..index]
                    .iter()
                    .all(|other| !orientation.abs_diff_eq(*other, 0.001)
                        && !orientation.abs_diff_eq(-*other, 0.001))
            );
        }
    }

    #[test]
    fn non_physical_cube_sets_still_display_the_selected_label_on_top() {
        let faces = ["a", "b", "c", "d", "e", "f", "g"]
            .map(String::from)
            .to_vec();
        assert_eq!(displayed_labels(&faces, 6)[0], "g");

        let one_face = vec![String::from("qu")];
        assert_eq!(
            displayed_labels(&one_face, 0),
            vec!["qu", "qu", "qu", "qu", "qu", "qu"]
        );
    }

    #[test]
    fn ribbon_grows_holds_and_shrinks_in_path_order() {
        let positions = grid_positions(2);
        let [a, b, c] = [positions[0], positions[1], positions[2]];
        let mut highlights = HighlightState::default();
        highlight_path(&mut highlights, &[0, 1, 2]);
        let active = &mut highlights.0[0];
        let step = 1.0 / HIGHLIGHT_CELLS_PER_SECOND;
        let duration = step * (1.0 + 2.0_f32.sqrt());
        let mut points = Vec::new();
        active.elapsed = step * 1.5;
        assert!(active.trace(&positions, &mut points));
        assert_eq!(&points[..2], &[a, b]);
        assert!((points[2].distance(b) - DIE_SPACING * 0.5).abs() < 1e-5);

        active.elapsed = duration + HIGHLIGHT_HOLD_SECONDS * 0.5;
        assert!(active.trace(&positions, &mut points));
        assert_eq!(points, [a, b, c]);

        active.elapsed = duration + HIGHLIGHT_HOLD_SECONDS + step * 0.5;
        assert!(active.trace(&positions, &mut points));
        assert!(points[0].abs_diff_eq(a.midpoint(b), 1e-5));
        assert_eq!(&points[1..], &[b, c]);

        active.elapsed = 2.0 * duration + HIGHLIGHT_HOLD_SECONDS + 0.01;
        assert!(!active.trace(&positions, &mut points));
        assert!(points.is_empty());
    }

    #[test]
    fn board_highlight_requests_use_the_existing_word_path_visualization() {
        let mut app = App::new();
        app.add_message::<MatchNotice>()
            .add_message::<BoardHighlightRequest>()
            .init_resource::<HighlightState>()
            .add_systems(Update, consume_highlight_requests);

        app.world_mut()
            .write_message(BoardHighlightRequest {
                path: vec![0, 1, 5],
            })
            .unwrap();
        app.update();

        let mut highlights = app.world_mut().resource_mut::<HighlightState>();
        highlights.0[0].elapsed = 0.3;
        let original_color = highlights.0[0].color;
        app.world_mut()
            .write_message(BoardHighlightRequest {
                path: vec![2, 3, 7],
            })
            .unwrap();
        app.update();

        let highlights = &app.world().resource::<HighlightState>().0;
        assert_eq!(highlights.len(), 2);
        assert_eq!(highlights[0].path, [0, 1, 5]);
        assert_eq!(highlights[0].color, original_color);
        assert_eq!(highlights[0].elapsed, 0.3);
        assert_eq!(highlights[1].path, [2, 3, 7]);
        assert_eq!(highlights[1].elapsed, 0.0);
        for highlight in highlights {
            assert!(
                HIGHLIGHT_PALETTE
                    .iter()
                    .any(|color| color.with_alpha(HIGHLIGHT_OPACITY) == highlight.color)
            );
        }
    }
}
