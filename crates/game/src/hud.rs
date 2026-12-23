// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

use std::time::Duration;

use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use word_grid_game_core::MatchPhase;
use word_grid_solver::{FoundWord, GridSolver};

use crate::board::BoardHighlightRequest;
use crate::content::{ContentCatalog, DictionaryAsset};
use crate::flow::{RoundScreen, Screen};
use crate::handwriting::{Handwriting, HandwritingPlugin, HandwritingStyle, StrokeFont};
use crate::match_plugin::{ActiveMatch, GameSet, LOCAL_PLAYER, MatchNotice, PlayerIntent};
use crate::solutions::{SolutionWord, spawn_solution_words};

const DRAFT_EMS_PER_SECOND: f32 = 24.0;
const DRAFT_HEIGHT: f32 = 44.0;

#[derive(Component)]
struct HudInput;

#[derive(Component)]
struct HudFeedback;

#[derive(Component)]
struct RoundTotal;

#[derive(Component)]
struct RoundTimer;

#[derive(Component)]
struct EndRoundButton;

#[derive(Component)]
struct WordList;

#[derive(Component)]
struct ReviewWordList;

#[derive(Component, Default)]
struct ReviewSearch(String);

fn search_label(prefix: &str, count: usize) -> String {
    if prefix.is_empty() {
        return format!("ALL SOLUTIONS - {count}\nType to search");
    }
    let matches = match count {
        0 => "No matches".into(),
        1 => "1 match".into(),
        _ => format!("{count} matches"),
    };
    format!(
        "Search: {}\n{matches}   Esc to clear",
        prefix.to_ascii_uppercase()
    )
}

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
    pub feedback: String,
}

#[derive(Resource, Default, PartialEq, Eq)]
struct RenderedWordList {
    completed_rounds: usize,
    submissions: usize,
    active: bool,
}

#[derive(Resource, Default)]
struct ReviewSolution {
    words: Vec<FoundWord>,
}

#[derive(Resource)]
struct HudFonts {
    draft: StrokeFont,
    submitted_word: Handle<Font>,
}

impl FromWorld for HudFonts {
    fn from_world(world: &mut World) -> Self {
        let draft = StrokeFont::from_svg(include_str!("../../../assets/fonts/EMSNeato.svg"))
            .expect("EMS Neato must be a valid SVG stroke font");
        let submitted_word = world.resource_mut::<Assets<Font>>().add(Font::from_bytes(
            include_bytes!("../../../assets/fonts/BadScript-Regular.ttf").to_vec(),
        ));
        Self {
            draft,
            submitted_word,
        }
    }
}

type HudQueries<'w, 's> = (
    Query<'w, 's, &'static mut Text, With<HudFeedback>>,
    Query<'w, 's, &'static mut Text, With<RoundTotal>>,
    Query<'w, 's, &'static mut Text, With<RoundTimer>>,
    Query<'w, 's, &'static mut Node, With<EndRoundButton>>,
);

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

type ScrollableWordListQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ScrollPosition,
        &'static ComputedNode,
        Has<ReviewWordList>,
    ),
    Or<(With<WordList>, With<ReviewWordList>)>,
>;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(InputDraft {
            feedback: "Click adjacent dice; type a word; Enter submits.".into(),
            ..default()
        })
        .init_resource::<Assets<Font>>()
        .init_resource::<HudFonts>()
        .init_resource::<RenderedWordList>()
        .init_resource::<ReviewSolution>()
        .add_plugins(HandwritingPlugin)
        .add_systems(Update, search_review_words.in_set(GameSet::Input))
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
                scroll_word_lists,
                (consume_notices, refresh_draft, refresh_hud, refresh_review).chain(),
            )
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
            parent.spawn((
                ReviewSearch::default(),
                Text::new(search_label("", solution.words.len())),
                TextFont {
                    font_size: FontSize::Px(17.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.82, 0.35)),
            ));
            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        min_height: Val::Px(80.0),
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(5.0),
                        overflow: Overflow::scroll_y(),
                        ..default()
                    },
                    ScrollPosition::default(),
                    ReviewWordList,
                ))
                .with_children(|list| {
                    spawn_solution_words(
                        list,
                        &solution.words,
                        game.0.rules().scoring(),
                        &submitted,
                    );
                });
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

fn search_review_words(
    mut events: MessageReader<KeyboardInput>,
    mut search: Query<(&mut ReviewSearch, &mut Text)>,
    mut list: Query<&mut ScrollPosition, With<ReviewWordList>>,
    mut rows: Query<(&SolutionWord, &mut Node)>,
) {
    let Ok((mut search, mut label)) = search.single_mut() else {
        // Discard gameplay keystrokes before entering review.
        events.clear();
        return;
    };
    for event in events.read().filter(|event| event.state.is_pressed()) {
        match event.key_code {
            KeyCode::Backspace => {
                search.0.pop();
            }
            KeyCode::Escape => search.0.clear(),
            _ => {
                if let Some(text) = &event.text {
                    search.0.extend(
                        text.chars()
                            .filter(char::is_ascii_alphabetic)
                            .map(|c| c.to_ascii_lowercase()),
                    );
                }
            }
        }
    }
    if !search.is_changed() {
        return;
    }

    let mut count = 0;
    for (word, mut node) in &mut rows {
        let display = if word.word.starts_with(&search.0) {
            count += 1;
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    label.0 = search_label(&search.0, count);
    if let Ok(mut scroll) = list.single_mut() {
        scroll.y = 0.0;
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

fn setup_hud(mut commands: Commands, fonts: Res<HudFonts>) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(16.0),
                top: Val::Px(16.0),
                width: Val::Px(300.0),
                height: Val::Px(560.0),
                padding: UiRect::all(Val::Px(16.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.08, 0.06, 0.04, 0.88)),
            DespawnOnExit(Screen::Match),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("WORD GRID"),
                TextFont {
                    font_size: FontSize::Px(24.0),
                    ..default()
                },
                TextColor::WHITE,
            ));
            parent.spawn((
                Text::new("03:00"),
                TextFont {
                    font_size: FontSize::Px(36.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.82, 0.35)),
                RoundTimer,
            ));
            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        min_height: Val::Px(42.0),
                        padding: UiRect::horizontal(Val::Px(12.0)),
                        align_items: AlignItems::Center,
                        border_radius: BorderRadius::all(Val::Px(6.0)),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                ))
                .with_children(|input| {
                    input.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(DRAFT_HEIGHT),
                            ..default()
                        },
                        ImageNode {
                            color: Color::BLACK,
                            ..default()
                        },
                        Handwriting::new(
                            fonts.draft.clone(),
                            HandwritingStyle {
                                font_size: 28.0,
                                stroke_width: 1.75,
                                ems_per_second: DRAFT_EMS_PER_SECOND,
                            },
                        ),
                        HudInput,
                    ));
                });
            parent.spawn((
                Text::new("Click dice or type a word, then press Enter."),
                TextFont {
                    font_size: FontSize::Px(15.0),
                    ..default()
                },
                TextColor(Color::srgb(0.95, 0.7, 0.5)),
                HudFeedback,
            ));
            parent.spawn((
                Text::new("FOUND WORDS"),
                TextFont {
                    font_size: FontSize::Px(17.0),
                    ..default()
                },
                TextColor::WHITE,
            ));
            parent.spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(4.0),
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
                ScrollPosition::default(),
                WordList,
            ));
            parent.spawn((
                Text::new("ROUND TOTAL: 0"),
                TextFont {
                    font_size: FontSize::Px(20.0),
                    ..default()
                },
                TextColor::WHITE,
                RoundTotal,
            ));
            parent
                .spawn((
                    Button,
                    EndRoundButton,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(46.0),
                        display: Display::None,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.28, 0.18, 0.11)),
                ))
                .with_children(|button| {
                    button.spawn((Text::new("END ROUND"), TextColor::WHITE));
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
    keys: Res<ButtonInput<KeyCode>>,
    mut input: ResMut<InputDraft>,
    mut intents: MessageWriter<PlayerIntent>,
) {
    for event in events.read() {
        if !event.state.is_pressed() {
            continue;
        }
        if event.key_code == KeyCode::Backspace {
            delete_last_input(&mut input);
        } else if event.key_code == KeyCode::Enter {
            continue;
        } else if let Some(text) = &event.text {
            input.typed.push_str(text);
            input.path.clear();
        }
    }
    if keys.just_pressed(KeyCode::Escape) {
        input.path.clear();
        input.typed.clear();
    }
    if keys.just_pressed(KeyCode::Enter) {
        if input.typed.is_empty() {
            intents.write(PlayerIntent::SubmitPath(input.path.clone()));
        } else {
            intents.write(PlayerIntent::SubmitText(input.typed.clone()));
        }
        input.path.clear();
        input.typed.clear();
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
        match notice {
            MatchNotice::RoundStarted => {
                input.path.clear();
                input.typed.clear();
                input.feedback = "Rolling the dice...".into();
            }
            MatchNotice::RoundBegan => {
                input.feedback = "Go! Click adjacent dice or type a word.".into();
            }
            MatchNotice::SubmissionAccepted(submission) => {
                input.feedback = format!(
                    "Accepted {} (+{})",
                    submission.word().to_uppercase(),
                    submission.base_score()
                );
            }
            MatchNotice::SubmissionRejected(error) => input.feedback.clone_from(error),
            MatchNotice::RoundFinished(_) => {
                input.path.clear();
                input.typed.clear();
                input.feedback = "Time! Review your round.".into();
            }
            MatchNotice::MatchFinished => {
                input.feedback = "Match complete.".into();
            }
            MatchNotice::MatchExited => {
                input.path.clear();
                input.typed.clear();
            }
        }
    }
}

fn scroll_word_lists(
    mut wheel_events: MessageReader<MouseWheel>,
    round_screen: Res<State<RoundScreen>>,
    mut lists: ScrollableWordListQuery,
) {
    let mut delta = 0.0;
    for event in wheel_events.read() {
        delta -= event.y
            * if event.unit == MouseScrollUnit::Line {
                24.0
            } else {
                1.0
            };
    }
    if delta == 0.0 {
        return;
    }

    let reviewing = *round_screen.get() == RoundScreen::Review;
    for (mut position, computed, review_list) in &mut lists {
        if review_list != reviewing {
            continue;
        }
        let max_offset = (computed.content_size().y - computed.size().y).max(0.0)
            * computed.inverse_scale_factor();
        position.y = (position.y + delta).clamp(0.0, max_offset);
    }
}

fn refresh_draft(
    game: Res<ActiveMatch>,
    input: Res<InputDraft>,
    mut draft: Query<&mut Handwriting, With<HudInput>>,
) {
    let Ok(mut draft) = draft.single_mut() else {
        return;
    };
    if input.typed.is_empty() {
        let word = game
            .0
            .current_round()
            .and_then(|round| round.board().grid().word_for_path(&input.path).ok())
            .unwrap_or_default();
        draft.set_text(&word.to_lowercase(), false);
    } else {
        draft.set_text(&input.typed.to_lowercase(), true);
    }
}

fn refresh_hud(
    game: Res<ActiveMatch>,
    input: Res<InputDraft>,
    fonts: Res<HudFonts>,
    mut commands: Commands,
    mut queries: ParamSet<HudQueries>,
    word_list: Query<Entity, With<WordList>>,
    mut rendered: ResMut<RenderedWordList>,
) {
    if let Ok(mut text) = queries.p0().single_mut() {
        text.0 = input.feedback.clone();
    }
    if let Ok(mut text) = queries.p1().single_mut() {
        let score = if game.0.current_round().is_some() {
            game.0.current_score(LOCAL_PLAYER).unwrap_or_default()
        } else {
            game.0
                .completed_rounds()
                .last()
                .and_then(|round| round.player(LOCAL_PLAYER))
                .map_or(0, |player| player.score())
        };
        text.0 = format!("ROUND TOTAL: {score}");
    }
    if let Ok(mut text) = queries.p2().single_mut() {
        text.0 = game.0.current_round().map_or_else(
            || "00:00".into(),
            |round| format_duration(round.remaining()),
        );
    }
    if let Ok(mut node) = queries.p3().single_mut() {
        node.display = if game.0.phase() == MatchPhase::Playing {
            Display::Flex
        } else {
            Display::None
        };
    }

    let mut words = if let Some(round) = game.0.current_round() {
        round
            .submissions(LOCAL_PLAYER)
            .iter()
            .cloned()
            .map(|submission| (submission, false))
            .collect::<Vec<_>>()
    } else {
        game.0
            .completed_rounds()
            .last()
            .and_then(|round| round.player(LOCAL_PLAYER))
            .map(|result| {
                result
                    .scored()
                    .iter()
                    .cloned()
                    .map(|submission| (submission, false))
                    .chain(
                        result
                            .canceled()
                            .iter()
                            .cloned()
                            .map(|submission| (submission, true)),
                    )
                    .collect()
            })
            .unwrap_or_default()
    };
    let version = RenderedWordList {
        completed_rounds: game.0.completed_rounds().len(),
        submissions: words.len(),
        active: game.0.current_round().is_some(),
    };
    if *rendered == version {
        return;
    }
    *rendered = version;
    let Ok(list) = word_list.single() else {
        return;
    };
    commands.entity(list).despawn_related::<Children>();
    words.sort_by(|(left, _), (right, _)| {
        right
            .word()
            .chars()
            .count()
            .cmp(&left.word().chars().count())
            .then_with(|| left.word().cmp(right.word()))
    });
    commands.entity(list).with_children(|parent| {
        for (found, canceled) in words {
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                })
                .with_children(|row| {
                    let word = found.word().to_lowercase();
                    row.spawn((
                        Text::new(if canceled {
                            format!("{word} (duplicate)")
                        } else {
                            word
                        }),
                        TextFont {
                            font: fonts.submitted_word.clone().into(),
                            font_size: FontSize::Px(18.0),
                            ..default()
                        },
                        TextColor(if canceled {
                            Color::srgb(0.65, 0.6, 0.55)
                        } else {
                            Color::WHITE
                        }),
                    ));
                    row.spawn((
                        Text::new(found.base_score().to_string()),
                        TextFont {
                            font_size: FontSize::Px(18.0),
                            ..default()
                        },
                        TextColor(Color::srgb(1.0, 0.82, 0.35)),
                    ));
                });
        }
    });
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
        DRAFT_HEIGHT, HudFonts, HudInput, HudPlugin, InputDraft, ReturnToMenuButton,
        ReviewSolution, WordList, delete_last_input, format_duration, sort_solved_words,
    };
    use crate::{
        board::BoardPlugin,
        content::{ContentCatalog, DictionaryAsset},
        flow::{FlowPlugin, RoundScreen, Screen},
        match_plugin::{ActiveMatch, GameSet, LOCAL_PLAYER, MatchPlugin, PlayerIntent},
    };

    #[test]
    fn review_search_filters_prefixes_and_resets_scroll() {
        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .add_systems(Update, super::search_review_words);
        let heading = app
            .world_mut()
            .spawn((super::ReviewSearch::default(), Text::default()))
            .id();
        let list = app
            .world_mut()
            .spawn((super::ReviewWordList, ScrollPosition::default()))
            .id();
        let rows = ["cat", "car", "scat"].map(|word| {
            app.world_mut()
                .spawn((
                    super::SolutionWord {
                        word: word.into(),
                        path: vec![],
                        was_submitted: word == "cat",
                    },
                    Node::default(),
                ))
                .id()
        });
        app.update();
        app.world_mut().get_mut::<ScrollPosition>(list).unwrap().y = 100.0;
        for (key_code, text, visible, status) in [
            (KeyCode::KeyC, "C", [true, true, false], "2 matches"),
            (KeyCode::KeyA, "a", [true, true, false], "2 matches"),
            (KeyCode::KeyT, "t", [true, false, false], "1 match"),
            (KeyCode::KeyX, "x", [false; 3], "No matches"),
            (KeyCode::Backspace, "", [true, false, false], "1 match"),
            (KeyCode::Escape, "", [true; 3], "ALL SOLUTIONS - 3"),
        ] {
            app.world_mut().write_message(KeyboardInput {
                key_code,
                logical_key: Key::Character(text.into()),
                state: ButtonState::Pressed,
                text: Some(text.into()),
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
            app.update();
            assert_eq!(
                rows.map(|id| app.world().get::<Node>(id).unwrap().display != Display::None),
                visible
            );
            assert!(app.world().get::<Text>(heading).unwrap().0.contains(status));
            assert_eq!(app.world().get::<ScrollPosition>(list).unwrap().y, 0.0);
        }
    }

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
            .query_filtered::<Entity, With<HudInput>>()
            .single(app.world())
            .unwrap();
        // The headless app omits UI layout, so supply the entry's computed size.
        let mut node = app.world_mut().get_mut::<ComputedNode>(draft).unwrap();
        let width = 244;
        node.size = Vec2::new(width as f32, DRAFT_HEIGHT);
        node.inverse_scale_factor = 1.0;
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            16,
        )));

        let ink_pixels = |app: &App, rows| {
            let node = app.world().get::<ImageNode>(draft).unwrap();
            app.world()
                .resource::<Assets<Image>>()
                .get(&node.image)
                .unwrap()
                .data
                .as_ref()
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .take(width * rows)
                .filter(|pixel| pixel[3] != 0)
                .count()
        };
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyA,
            logical_key: Key::Character("A".into()),
            state: ButtonState::Pressed,
            text: Some("A".into()),
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        let height = DRAFT_HEIGHT as usize;
        let partial_ink = ink_pixels(app, height);
        assert!(partial_ink > 0);
        app.update();
        assert!(ink_pixels(app, height) > partial_ink);
        for _ in 0..8 {
            app.update();
        }
        // EMS Neato's capital A reaches this region, while lowercase a stays below it.
        assert_eq!(ink_pixels(app, 12), 0);

        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Backspace,
            logical_key: Key::Backspace,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert_eq!(ink_pixels(app, height), 0);
        app.insert_resource(TimeUpdateStrategy::Automatic);
    }

    #[test]
    fn both_menu_presets_support_rounds_review_and_return_to_menu() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            StatesPlugin,
            GizmoPlugin,
        ))
        .insert_state(Screen::Menu)
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<DictionaryAsset>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<KeyboardInput>()
        .add_message::<MouseWheel>()
        .insert_resource(ContentCatalog {
            rules: GameRules::normal(CubeSet::standard_new()).unwrap(),
            dictionary: Handle::default(),
            cube_scene: Handle::default(),
        })
        .configure_sets(
            Update,
            (GameSet::Input, GameSet::Domain, GameSet::Presentation).chain(),
        )
        .add_plugins((FlowPlugin, MatchPlugin, BoardPlugin, HudPlugin));

        app.update();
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
                let submitted_font = app.world().resource::<HudFonts>().submitted_word.clone();
                if let Ok(rows) = app
                    .world_mut()
                    .query_filtered::<&Children, With<WordList>>()
                    .single(app.world())
                {
                    assert_eq!(rows.len(), expected_count);
                    for row in rows {
                        let word = app.world().get::<Children>(*row).unwrap()[0];
                        let text_font = app.world().get::<TextFont>(word).unwrap();
                        assert_eq!(text_font.font, FontSource::Handle(submitted_font.clone()));
                        let label = &app.world().get::<Text>(word).unwrap().0;
                        assert_eq!(*label, label.to_lowercase());
                    }
                } else {
                    assert_eq!(expected_count, 0);
                }

                app.world_mut()
                    .write_message(PlayerIntent::EndRound)
                    .unwrap();
                app.update();
                app.update();
                assert_eq!(
                    *app.world().resource::<State<RoundScreen>>().get(),
                    RoundScreen::Review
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
            ..Default::default()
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
