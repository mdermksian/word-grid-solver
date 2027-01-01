// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

use std::time::Duration;

use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;
use word_grid_game_core::MatchPhase;
use word_grid_solver::{FoundWord, GridSolver};

use crate::board::BoardHighlightRequest;
use crate::content::{ContentCatalog, DictionaryAsset};
use crate::flow::{RoundScreen, Screen};
use crate::match_plugin::{ActiveMatch, GameSet, LOCAL_PLAYER, MatchNotice, PlayerIntent};
use crate::score_sheet::{self, ScoreSheet, SheetFonts};
use crate::solutions::{SolutionWord, spawn_solution_list};

#[derive(Component)]
struct RoundTimer;

#[derive(Component)]
struct EndRoundButton;

#[derive(Component)]
struct ReviewTitle;

#[derive(Component)]
struct ReviewSummary;

#[derive(Component)]
struct NextRoundButton;

#[derive(Component)]
struct FinishMatchButton;

#[derive(Component)]
struct ReturnToMenuButton;

#[derive(Resource, Default)]
pub(crate) struct InputDraft {
    pub path: Vec<usize>,
    pub typed: String,
}

#[derive(Resource, Default)]
struct ReviewSolution {
    words: Vec<FoundWord>,
}

type ReviewQueries<'w, 's> = (
    Query<'w, 's, &'static mut Text, With<ReviewTitle>>,
    Query<'w, 's, &'static mut Text, With<ReviewSummary>>,
    Query<'w, 's, &'static mut Node, With<NextRoundButton>>,
    Query<'w, 's, &'static mut Node, With<FinishMatchButton>>,
    Query<'w, 's, &'static mut Node, With<ReturnToMenuButton>>,
);

type ReviewButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        Has<NextRoundButton>,
        Has<FinishMatchButton>,
        Has<ReturnToMenuButton>,
    ),
    (Changed<Interaction>, With<Button>),
>;

type ReviewWordButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static SolutionWord,
        &'static mut BackgroundColor,
    ),
    (Changed<Interaction>, With<Button>),
>;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InputDraft>()
            .init_resource::<Assets<Font>>()
            .init_resource::<SheetFonts>()
            .init_resource::<ReviewSolution>()
            .add_plugins(crate::handwriting::HandwritingPlugin)
            .add_systems(OnEnter(Screen::Match), setup_hud)
            .add_systems(
                OnEnter(RoundScreen::Review),
                (prepare_review_solution, setup_review).chain(),
            )
            .add_systems(
                Update,
                (keyboard_input, end_round_button)
                    .in_set(GameSet::Input)
                    .run_if(in_state(RoundScreen::Playing)),
            )
            .add_systems(
                Update,
                (review_buttons, review_word_buttons)
                    .in_set(GameSet::Input)
                    .run_if(in_state(RoundScreen::Review)),
            )
            .add_systems(
                Update,
                (
                    consume_notices,
                    score_sheet::update,
                    score_sheet::present,
                    refresh_hud,
                    refresh_review,
                )
                    .chain()
                    .in_set(GameSet::Presentation)
                    .run_if(in_state(Screen::Match))
                    .run_if(resource_exists::<ActiveMatch>),
            );
    }
}

fn prepare_review_solution(
    game: Res<ActiveMatch>,
    catalog: Res<ContentCatalog>,
    dictionaries: Res<Assets<DictionaryAsset>>,
    mut solution: ResMut<ReviewSolution>,
) {
    let Some(round) = game.0.completed_rounds().last() else {
        solution.words.clear();
        return;
    };
    let Some(dictionary) = dictionaries.get(&catalog.dictionary) else {
        solution.words.clear();
        return;
    };

    solution.words = GridSolver::new(dictionary.0.clone(), game.0.rules().minimum_word_length())
        .find_words(round.board().grid());
    sort_solved_words(&mut solution.words);
}

fn setup_review(mut commands: Commands, game: Res<ActiveMatch>, solution: Res<ReviewSolution>) {
    let submitted = game
        .0
        .completed_rounds()
        .last()
        .and_then(|round| round.player(LOCAL_PLAYER))
        .map(|result| {
            result
                .scored()
                .iter()
                .chain(result.canceled())
                .map(|submission| submission.word())
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(16.0),
                top: Val::Px(16.0),
                bottom: Val::Px(16.0),
                width: Val::Px(360.0),
                padding: UiRect::all(Val::Px(20.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: Val::Px(12.0),
                border_radius: BorderRadius::all(Val::Px(16.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.08, 0.06, 0.04, 0.96)),
            DespawnOnExit(RoundScreen::Review),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("ROUND COMPLETE"),
                TextFont {
                    font_size: FontSize::Px(32.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.82, 0.35)),
                ReviewTitle,
            ));
            parent.spawn((
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(21.0),
                    ..default()
                },
                TextColor::WHITE,
                ReviewSummary,
            ));
            spawn_solution_list(
                parent,
                &solution.words,
                game.0.rules().scoring(),
                &submitted,
                17.0,
            );
            parent
                .spawn((
                    Button,
                    NextRoundButton,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(48.0),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.73, 0.28, 0.08)),
                ))
                .with_children(|button| {
                    button.spawn((Text::new("PLAY ANOTHER ROUND"), TextColor::WHITE));
                });
            parent
                .spawn((
                    Button,
                    FinishMatchButton,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(48.0),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.28, 0.18, 0.11)),
                ))
                .with_children(|button| {
                    button.spawn((Text::new("FINISH MATCH"), TextColor::WHITE));
                });
            parent
                .spawn((
                    Button,
                    ReturnToMenuButton,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(48.0),
                        display: Display::None,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.73, 0.28, 0.08)),
                ))
                .with_children(|button| {
                    button.spawn((Text::new("RETURN TO MENU"), TextColor::WHITE));
                });
        });
}

fn sort_solved_words(words: &mut [FoundWord]) {
    words.sort_by(|left, right| {
        right
            .word
            .chars()
            .count()
            .cmp(&left.word.chars().count())
            .then_with(|| left.word.cmp(&right.word))
    });
}

fn review_buttons(interactions: ReviewButtonQuery, mut intents: MessageWriter<PlayerIntent>) {
    for (interaction, next_round, finish_match, return_to_menu) in &interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        if next_round {
            intents.write(PlayerIntent::StartNextRound);
        } else if finish_match {
            intents.write(PlayerIntent::FinishMatch);
        } else if return_to_menu {
            intents.write(PlayerIntent::LeaveMatch);
        }
    }
}

fn review_word_buttons(
    mut interactions: ReviewWordButtonQuery,
    mut highlights: MessageWriter<BoardHighlightRequest>,
) {
    for (interaction, word, mut background) in &mut interactions {
        match interaction {
            Interaction::Pressed => {
                background.0 = Color::srgb(0.76, 0.3, 0.08);
                highlights.write(BoardHighlightRequest {
                    path: word.path.clone(),
                });
            }
            Interaction::Hovered => {
                background.0 = if word.was_submitted {
                    Color::srgb(0.18, 0.46, 0.25)
                } else {
                    Color::srgb(0.42, 0.22, 0.1)
                };
            }
            Interaction::None => {
                background.0 = if word.was_submitted {
                    Color::srgb(0.12, 0.32, 0.18)
                } else {
                    Color::srgb(0.22, 0.15, 0.1)
                };
            }
        }
    }
}

fn setup_hud(mut commands: Commands, fonts: Res<SheetFonts>, images: Res<Assets<Image>>) {
    commands.spawn((
        ScoreSheet::bundle(&fonts, &images),
        DespawnOnExit(Screen::Match),
    ));

    // Only the timer contributes to the centered width. The button sits outside it.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.),
                top: Val::Vh(2.),
                align_items: AlignItems::Center,
                ..default()
            },
            UiTransform::from_translation(Val2::percent(-50., 0.)),
            DespawnOnExit(Screen::Match),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("03:00"),
                TextFont {
                    font_size: FontSize::Px(36.),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.82, 0.35)),
                RoundTimer,
            ));
            parent
                .spawn((
                    Button,
                    EndRoundButton,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(100.),
                        margin: UiRect::left(Val::Px(16.)),
                        padding: UiRect::axes(Val::Px(16.), Val::Px(7.)),
                        display: Display::None,
                        border_radius: BorderRadius::all(Val::Px(8.)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.06, 0.04, 0.75)),
                ))
                .with_children(|button| {
                    button.spawn((
                        Text::new("Finish"),
                        TextFont {
                            font_size: FontSize::Px(18.),
                            ..default()
                        },
                        TextColor::WHITE,
                    ));
                });
        });
}

fn end_round_button(
    buttons: Query<&Interaction, (Changed<Interaction>, With<EndRoundButton>)>,
    mut intents: MessageWriter<PlayerIntent>,
) {
    if buttons
        .iter()
        .any(|interaction| *interaction == Interaction::Pressed)
    {
        intents.write(PlayerIntent::EndRound);
    }
}

fn keyboard_input(
    mut events: MessageReader<KeyboardInput>,
    mut input: ResMut<InputDraft>,
    mut intents: MessageWriter<PlayerIntent>,
) {
    // Process Enter in sequence so letters typed later in this frame start the next line.
    for event in events.read().filter(|event| event.state.is_pressed()) {
        match event.key_code {
            KeyCode::Backspace => delete_last_input(&mut input),
            KeyCode::Escape => {
                input.path.clear();
                input.typed.clear();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if !input.typed.is_empty() {
                    intents.write(PlayerIntent::SubmitText(std::mem::take(&mut input.typed)));
                } else if !input.path.is_empty() {
                    intents.write(PlayerIntent::SubmitPath(std::mem::take(&mut input.path)));
                }
            }
            _ => {
                if let Some(text) = &event.text {
                    input.typed.push_str(text);
                    input.path.clear();
                }
            }
        }
    }
}

fn delete_last_input(input: &mut InputDraft) {
    if input.typed.is_empty() {
        input.path.pop();
    } else {
        input.typed.pop();
    }
}

fn consume_notices(mut notices: MessageReader<MatchNotice>, mut input: ResMut<InputDraft>) {
    for notice in notices.read() {
        if matches!(
            notice,
            MatchNotice::RoundStarted | MatchNotice::RoundFinished(_) | MatchNotice::MatchExited
        ) {
            input.path.clear();
            input.typed.clear();
        }
    }
}

fn refresh_hud(
    game: Res<ActiveMatch>,
    mut timer: Query<&mut Text, With<RoundTimer>>,
    mut finish: Query<&mut Node, With<EndRoundButton>>,
) {
    if let Ok(mut text) = timer.single_mut() {
        text.0 = game.0.current_round().map_or_else(
            || "00:00".into(),
            |round| format_duration(round.remaining()),
        );
    }
    if let Ok(mut node) = finish.single_mut() {
        node.display = if game.0.phase() == MatchPhase::Playing {
            Display::Flex
        } else {
            Display::None
        };
    }
}

fn refresh_review(
    game: Res<ActiveMatch>,
    solution: Res<ReviewSolution>,
    mut queries: ParamSet<ReviewQueries>,
) {
    let complete = game.0.phase() == MatchPhase::Complete;
    {
        let mut titles = queries.p0();
        let Ok(mut title) = titles.single_mut() else {
            return;
        };
        title.0 = if complete {
            "MATCH COMPLETE".into()
        } else {
            format!("ROUND {} COMPLETE", game.0.completed_rounds().len())
        };
    }

    let round_score = game
        .0
        .completed_rounds()
        .last()
        .and_then(|round| round.player(LOCAL_PLAYER))
        .map_or(0, |player| player.score());
    let word_count = game
        .0
        .completed_rounds()
        .last()
        .and_then(|round| round.player(LOCAL_PLAYER))
        .map_or(0, |player| player.scored().len());
    let total_score = game.0.total_score(LOCAL_PLAYER).unwrap_or_default();
    if let Ok(mut summary) = queries.p1().single_mut() {
        summary.0 = if complete {
            format!(
                "{} rounds played\nFINAL SCORE: {total_score}",
                game.0.completed_rounds().len()
            )
        } else {
            format!(
                "Words found: {word_count} of {}\nRound score: {round_score}\nMatch total: {total_score}",
                solution.words.len()
            )
        };
    }
    if let Ok(mut node) = queries.p2().single_mut() {
        node.display = if complete {
            Display::None
        } else {
            Display::Flex
        };
    }
    if let Ok(mut node) = queries.p3().single_mut() {
        node.display = if complete {
            Display::None
        } else {
            Display::Flex
        };
    }
    if let Ok(mut node) = queries.p4().single_mut() {
        node.display = if complete {
            Display::Flex
        } else {
            Display::None
        };
    }
}

fn format_duration(duration: Option<Duration>) -> String {
    let Some(duration) = duration else {
        return "NO LIMIT".into();
    };
    let seconds = duration.as_secs_f32().ceil() as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{
        gizmos::GizmoPlugin,
        input::{
            ButtonState,
            keyboard::{Key, KeyboardInput},
            mouse::MouseWheel,
        },
        prelude::*,
        state::app::StatesPlugin,
        time::TimeUpdateStrategy,
    };
    use word_grid_game_core::{CubeSet, Dictionary, GameRules};
    use word_grid_solver::FoundWord;

    use super::{
        HudPlugin, InputDraft, ReturnToMenuButton, ReviewSolution, ScoreSheet, delete_last_input,
        format_duration, sort_solved_words,
    };
    use crate::{
        board::BoardPlugin,
        content::{ContentCatalog, DictionaryAsset},
        flow::{FlowPlugin, RoundScreen, Screen},
        match_plugin::{ActiveMatch, GameSet, LOCAL_PLAYER, MatchPlugin, PlayerIntent},
    };

    fn press_menu_button(app: &mut App, label: &str) -> Entity {
        let entity = app
            .world_mut()
            .query_filtered::<(Entity, &Children), With<Button>>()
            .iter(app.world())
            .find(|(_, children)| {
                children.iter().any(|child| {
                    app.world()
                        .get::<Text>(child)
                        .is_some_and(|text| text.0 == label)
                })
            })
            .map(|(entity, _)| entity)
            .unwrap_or_else(|| panic!("the menu should offer {label}"));
        app.world_mut()
            .entity_mut(entity)
            .insert(Interaction::Pressed);
        entity
    }

    fn assert_keyboard_animates_draft(app: &mut App) {
        let draft = app
            .world_mut()
            .query_filtered::<Entity, With<ScoreSheet>>()
            .single(app.world())
            .unwrap();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            16,
        )));

        let ink_pixels = |app: &App| {
            let node = app.world().get::<ImageNode>(draft).unwrap();
            let image = app
                .world()
                .resource::<Assets<Image>>()
                .get(&node.image)
                .unwrap();
            image
                .data
                .as_ref()
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(i, pixel)| {
                    let x = i % image.width() as usize;
                    let y = i / image.width() as usize;
                    (80..430).contains(&x)
                        && (92..146).contains(&y)
                        && pixel[0] < 160
                        && pixel[3] == 255
                })
                .count()
        };
        let empty_line = ink_pixels(app);
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyA,
            logical_key: Key::Character("A".into()),
            state: ButtonState::Pressed,
            text: Some("A".into()),
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        let partial_ink = ink_pixels(app);
        assert!(partial_ink > 0);
        app.update();
        assert!(ink_pixels(app) > partial_ink);
        for _ in 0..8 {
            app.update();
        }
        assert_eq!(
            app.world().get::<ScoreSheet>(draft).unwrap().draft_text(),
            "a"
        );

        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Backspace,
            logical_key: Key::Backspace,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert_eq!(ink_pixels(app), empty_line);
        app.insert_resource(TimeUpdateStrategy::Automatic);
    }

    #[test]
    fn notebook_and_controls_fit_the_viewport() {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        use bevy::ui::UiGlobalTransform;
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            ImagePlugin::default(),
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
        ))
        .init_asset::<TextureAtlasLayout>()
        .init_resource::<super::SheetFonts>()
        .add_systems(Startup, super::setup_hud)
        .add_systems(Update, super::score_sheet::present);
        let world = app.world_mut();
        let camera = world.spawn(Camera2d).id();
        world.run_schedule(Startup);
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        let notebook = world
            .query_filtered::<Entity, With<ScoreSheet>>()
            .single(world)
            .unwrap();
        let finish = world
            .query_filtered::<Entity, With<super::EndRoundButton>>()
            .single(world)
            .unwrap();
        world.get_mut::<Node>(finish).unwrap().display = Display::Flex;
        for (w, h) in [(1280, 720), (1024, 768), (2560, 1080)] {
            world.get_mut::<Camera>(camera).unwrap().computed = ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(w, h),
                    scale_factor: 1.,
                }),
                ..default()
            };
            world.run_schedule(PostUpdate);
            let center = Vec2::new(w as f32, h as f32) * 0.5;
            let mut timer_query = world
                .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<super::RoundTimer>>();
            let (page, pos) = world
                .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<ScoreSheet>>()
                .single(world)
                .unwrap();
            let (clock, time_pos) = timer_query.single(world).unwrap();
            let button_pos = world.get::<UiGlobalTransform>(finish).unwrap();
            let button = world.get::<ComputedNode>(finish).unwrap();
            assert!((pos.translation.y - center.y).abs() < 1.);
            assert!(pos.translation.x + page.size().x * 0.5 <= center.x - 0.38 * h as f32);
            assert!((page.size().y - 0.75 * h as f32).abs() < 1.);
            let width = page.size().x;
            let open_x = pos.translation.x;
            let original_width =
                (w as f32 * 0.48 - h as f32 * 0.39).clamp(0.19 * h as f32, 0.52 * h as f32);
            assert!((width - original_width).abs() <= 1.);
            assert!(clock.size().x > 0. && (time_pos.translation.x - center.x).abs() < 1.);
            assert!((button_pos.translation.y - time_pos.translation.y).abs() < 1.);
            assert!(
                button_pos.translation.x - button.size().x * 0.5 > center.x + clock.size().x * 0.5
            );
            for hidden in [true, false] {
                world.entity_mut(notebook).insert(Interaction::Pressed);
                world.run_schedule(Update);
                world.run_schedule(PostUpdate);
                let x = world
                    .get::<UiGlobalTransform>(notebook)
                    .unwrap()
                    .translation
                    .x;
                if hidden {
                    assert!((21.0..=33.).contains(&(x + width / 2.)));
                } else {
                    assert!((x - open_x).abs() < 1.);
                }
                world.entity_mut(notebook).insert(Interaction::None);
                world.run_schedule(Update);
            }
        }
    }

    fn assert_board_camera(app: &mut App, blurred: bool) -> Entity {
        use bevy::post_process::dof::DepthOfField;

        let world = app.world_mut();
        let (camera, has_blur) = world
            .query_filtered::<(Entity, Has<DepthOfField>), With<Camera>>()
            .single(world)
            .unwrap();
        assert_eq!(has_blur, blurred);
        assert!(world.get::<EnvironmentMapLight>(camera).is_some());
        if blurred {
            assert_eq!(world.query::<&WorldAssetRoot>().iter(world).count(), 16);
        }
        camera
    }

    #[test]
    fn both_menu_presets_support_rounds_review_and_return_to_menu() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            ImagePlugin::default(),
            StatesPlugin,
            GizmoPlugin,
        ))
        .insert_state(Screen::Menu)
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<DictionaryAsset>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<KeyboardInput>()
        .add_message::<MouseWheel>()
        .insert_resource(ContentCatalog {
            rules: GameRules::normal(CubeSet::standard_new()).unwrap(),
            dictionary: Handle::default(),
            cube_scene: Handle::default(),
            table: default(),
            environment: default(),
        })
        .configure_sets(
            Update,
            (GameSet::Input, GameSet::Domain, GameSet::Presentation).chain(),
        )
        .add_plugins((FlowPlugin, MatchPlugin, BoardPlugin, HudPlugin));

        app.update();
        let preview = assert_board_camera(&mut app, true);
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<Button>>()
                .iter(app.world())
                .count(),
            3
        );
        press_menu_button(&mut app, "SOLVE BOARD");
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<Screen>>().get(),
            Screen::SolveBoard
        );
        assert_eq!(assert_board_camera(&mut app, true), preview);
        assert!(!app.world().contains_resource::<ActiveMatch>());
        assert!(app.should_exit().is_none());
        press_menu_button(&mut app, "BACK TO MAIN MENU");
        app.update();
        app.update();
        assert_eq!(*app.world().resource::<State<Screen>>().get(), Screen::Menu);

        press_menu_button(&mut app, "PLAY GAME");
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<Screen>>().get(),
            Screen::GameSetup
        );
        assert_eq!(assert_board_camera(&mut app, true), preview);
        assert!(!app.world().contains_resource::<ActiveMatch>());
        let custom = press_menu_button(&mut app, "Custom game");
        assert!(
            app.world()
                .get::<bevy::ui::InteractionDisabled>(custom)
                .is_none()
        );
        app.update();
        assert!(!app.world().contains_resource::<ActiveMatch>());
        let back = press_menu_button(&mut app, "BACK TO MAIN MENU");
        let node = app.world().get::<Node>(back).unwrap();
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(node.left, Val::Px(16.0));
        assert_eq!(node.top, Val::Px(16.0));
        app.update();
        app.update();
        assert_eq!(*app.world().resource::<State<Screen>>().get(), Screen::Menu);

        // Switching back to Normal also checks that Big does not change the catalog preset.
        for (label, rules) in [
            (
                "Standard game",
                GameRules::normal(CubeSet::standard_new()).unwrap(),
            ),
            ("Big game", GameRules::big()),
            (
                "Standard game",
                GameRules::normal(CubeSet::standard_new()).unwrap(),
            ),
        ] {
            press_menu_button(&mut app, "PLAY GAME");
            app.update();
            app.update();
            assert_eq!(
                *app.world().resource::<State<Screen>>().get(),
                Screen::GameSetup
            );
            press_menu_button(&mut app, label);
            app.update();
            app.update();
            assert!(!app.world().contains_resource::<ActiveMatch>());
            let displayed = app
                .world_mut()
                .query::<&Text>()
                .iter(app.world())
                .map(|text| text.0.clone())
                .collect::<Vec<_>>();
            assert!(displayed.contains(&"Game Setup".to_string()));
            assert!(displayed.contains(&format!("{} x {}", rules.grid_size(), rules.grid_size())));
            assert!(displayed.contains(&format!("{} letters", rules.minimum_word_length())));
            assert!(displayed.contains(&rules.cube_set().name().to_string()));
            for cube in rules.cube_set().cubes() {
                assert!(displayed.contains(&cube.faces().join(" / ")));
            }
            let start = press_menu_button(&mut app, "Start game");
            assert_eq!(
                app.world().get::<Node>(start).unwrap().margin.top,
                Val::Auto
            );
            app.update();
            app.update();

            assert_board_camera(&mut app, false);
            for round_index in 0..2 {
                let game = &app.world().resource::<ActiveMatch>().0;
                assert_eq!(game.rules(), &rules);
                assert_eq!(
                    game.current_round().unwrap().remaining(),
                    Some(Duration::from_secs(180))
                );
                assert_eq!(
                    game.current_round().unwrap().board().cubes().len(),
                    rules.grid_size().pow(2)
                );
                assert_eq!(
                    app.world_mut()
                        .query::<&WorldAssetRoot>()
                        .iter(app.world())
                        .count(),
                    rules.grid_size().pow(2)
                );

                app.world_mut()
                    .write_message(PlayerIntent::RollComplete)
                    .unwrap();
                app.update();
                app.update();
                // The UI renderer skips the transparent placeholder by ID, even if
                // its pixels have been replaced with an otherwise valid page.
                let page = app
                    .world_mut()
                    .query_filtered::<&ImageNode, With<ScoreSheet>>()
                    .single(app.world())
                    .unwrap();
                assert_ne!(page.image, bevy::image::TRANSPARENT_IMAGE_HANDLE);
                let images = app.world().resource::<Assets<Image>>();
                assert!(images.get(&page.image).unwrap().width() > 1);
                assert_eq!(
                    images
                        .get(&bevy::image::TRANSPARENT_IMAGE_HANDLE)
                        .unwrap()
                        .width(),
                    1
                );
                if label == "Big game" && round_index == 0 {
                    assert_keyboard_animates_draft(&mut app);
                }
                let paths = [vec![0, 1, 2], vec![0, 1, 2, 3]];
                let game = &app.world().resource::<ActiveMatch>().0;
                let grid = game.current_round().unwrap().board().grid();
                let words = paths
                    .iter()
                    .map(|path| grid.word_for_path(path).unwrap())
                    .collect::<Vec<_>>();
                let expected_count = words
                    .iter()
                    .filter(|word| word.len() >= rules.minimum_word_length())
                    .count();
                let dictionary = app
                    .world_mut()
                    .resource_mut::<Assets<DictionaryAsset>>()
                    .add(DictionaryAsset(Dictionary::from_words(words)));
                app.world_mut().resource_mut::<ContentCatalog>().dictionary = dictionary;
                for path in paths {
                    app.world_mut()
                        .write_message(PlayerIntent::SubmitPath(path))
                        .unwrap();
                }
                app.update();
                assert_eq!(
                    app.world()
                        .resource::<ActiveMatch>()
                        .0
                        .current_round()
                        .unwrap()
                        .submissions(LOCAL_PLAYER)
                        .len(),
                    expected_count
                );
                let sheet = app
                    .world_mut()
                    .query::<&ScoreSheet>()
                    .single(app.world())
                    .unwrap();
                let submissions = app
                    .world()
                    .resource::<ActiveMatch>()
                    .0
                    .current_round()
                    .unwrap()
                    .submissions(LOCAL_PLAYER);
                assert!(sheet.words().eq(submissions.iter().map(|s| s.word())));

                let finish = press_menu_button(&mut app, "Finish");
                assert_eq!(
                    app.world().get::<Node>(finish).unwrap().display,
                    Display::Flex
                );
                app.update();
                app.update();
                assert_eq!(
                    *app.world().resource::<State<RoundScreen>>().get(),
                    RoundScreen::Review
                );
                assert_eq!(
                    app.world().get::<Node>(finish).unwrap().display,
                    Display::None
                );
                let solution = app.world().resource::<ReviewSolution>();
                assert_eq!(solution.words.len(), expected_count);
                assert!(
                    solution
                        .words
                        .iter()
                        .all(|word| word.word.len() >= rules.minimum_word_length())
                );
                if round_index == 0 {
                    app.world_mut()
                        .write_message(PlayerIntent::StartNextRound)
                        .unwrap();
                    app.update();
                    app.update();
                }
            }
            app.world_mut()
                .write_message(PlayerIntent::FinishMatch)
                .unwrap();
            app.update();

            let button = app
                .world_mut()
                .query_filtered::<Entity, With<ReturnToMenuButton>>()
                .single(app.world())
                .unwrap();
            assert_eq!(
                app.world().get::<Node>(button).unwrap().display,
                Display::Flex
            );
            app.world_mut()
                .entity_mut(button)
                .insert(Interaction::Pressed);
            app.update();

            assert!(!app.world().contains_resource::<ActiveMatch>());
            assert_eq!(
                *app.world().resource::<State<Screen>>().get(),
                Screen::Match
            );
            app.update();
            assert_eq!(*app.world().resource::<State<Screen>>().get(), Screen::Menu);
            assert!(!app.world().contains_resource::<State<RoundScreen>>());
            assert_board_camera(&mut app, true);
            app.update();
        }

        assert!(app.should_exit().is_none());
        press_menu_button(&mut app, "QUIT");
        app.update();
        assert_eq!(app.should_exit(), Some(bevy::app::AppExit::Success));
    }

    #[test]
    fn backspace_removes_typed_text_before_a_selected_path() {
        let mut input = InputDraft {
            path: vec![1, 2],
            typed: "cat".into(),
        };

        delete_last_input(&mut input);
        assert_eq!(input.typed, "ca");
        assert_eq!(input.path, vec![1, 2]);

        input.typed.clear();
        delete_last_input(&mut input);
        assert_eq!(input.path, vec![1]);
    }

    #[test]
    fn formats_round_time_by_rounding_partial_seconds_up() {
        assert_eq!(
            format_duration(Some(Duration::from_millis(179_001))),
            "03:00"
        );
        assert_eq!(format_duration(Some(Duration::from_secs(9))), "00:09");
        assert_eq!(format_duration(None), "NO LIMIT");
    }

    #[test]
    fn review_words_sort_longest_first_then_alphabetically() {
        let mut words = ["dog", "apple", "ape", "apply"]
            .into_iter()
            .map(|word| FoundWord {
                word: word.into(),
                path: Vec::new(),
            })
            .collect::<Vec<_>>();

        sort_solved_words(&mut words);

        assert_eq!(
            words
                .into_iter()
                .map(|found| found.word)
                .collect::<Vec<_>>(),
            ["apple", "apply", "ape", "dog"]
        );
    }
}
