// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

use std::collections::HashSet;

use bevy::input::{
    keyboard::KeyboardInput,
    mouse::{MouseScrollUnit, MouseWheel},
};
use bevy::prelude::*;
use word_grid_game_core::ScoringTable;
use word_grid_solver::FoundWord;

use crate::match_plugin::GameSet;

#[derive(Component)]
pub(crate) struct SolutionWord {
    pub word: String,
    pub path: Vec<usize>,
    pub was_submitted: bool,
}

pub(crate) struct SolutionsPlugin;

impl Plugin for SolutionsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, search_solutions.in_set(GameSet::Input))
            .add_systems(Update, scroll_list.in_set(GameSet::Presentation));
    }
}

#[derive(Component)]
struct SolutionList;

#[derive(Component, Default)]
struct SolutionSearch(String);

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

fn search_solutions(
    mut events: MessageReader<KeyboardInput>,
    mut search: Query<(&mut SolutionSearch, &mut Text)>,
    mut list: Query<&mut ScrollPosition, With<SolutionList>>,
    mut rows: Query<(&SolutionWord, &mut Node)>,
) {
    let Ok((mut search, mut label)) = search.single_mut() else {
        // Discard keystrokes from gameplay and board entry.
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

fn scroll_list(
    mut wheel: MessageReader<MouseWheel>,
    mut lists: Query<(&mut ScrollPosition, &ComputedNode), With<SolutionList>>,
    sheet: Query<&bevy::ui::RelativeCursorPosition, With<crate::score_sheet::ScoreSheet>>,
) {
    let delta = wheel
        .read()
        .map(|event| {
            -event.y
                * if event.unit == MouseScrollUnit::Line {
                    24.0
                } else {
                    1.0
                }
        })
        .sum::<f32>();
    if delta == 0.0 || sheet.iter().any(|cursor| cursor.cursor_over()) {
        return;
    }
    for (mut scroll, computed) in &mut lists {
        let max_offset = (computed.content_size().y - computed.size().y).max(0.0)
            * computed.inverse_scale_factor();
        scroll.y = (scroll.y + delta).clamp(0.0, max_offset);
    }
}

pub(crate) fn spawn_solution_list(
    parent: &mut ChildSpawnerCommands,
    words: &[FoundWord],
    scoring: &ScoringTable,
    submitted: &HashSet<&str>,
    heading_size: f32,
) {
    parent.spawn((
        SolutionSearch::default(),
        Node {
            flex_shrink: 0.0,
            ..default()
        },
        Text::new(search_label("", words.len())),
        TextFont {
            font_size: FontSize::Px(heading_size),
            ..default()
        },
        TextColor(Color::srgb(1.0, 0.82, 0.35)),
    ));
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                overflow: Overflow::scroll_y(),
                ..default()
            },
            ScrollPosition::default(),
            SolutionList,
        ))
        .with_children(|list| {
            spawn_solution_words(list, words, scoring, submitted);
        });
}

fn spawn_solution_words(
    list: &mut ChildSpawnerCommands,
    words: &[FoundWord],
    scoring: &ScoringTable,
    submitted: &HashSet<&str>,
) {
    for solved in words {
        let was_submitted = submitted.contains(solved.word.as_str());
        list.spawn((
            Button,
            SolutionWord {
                word: solved.word.clone(),
                path: solved.path.clone(),
                was_submitted,
            },
            Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(36.0),
                padding: UiRect::horizontal(Val::Px(10.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(if was_submitted {
                Color::srgb(0.12, 0.32, 0.18)
            } else {
                Color::srgb(0.22, 0.15, 0.1)
            }),
        ))
        .with_children(|button| {
            button.spawn((
                Text::new(if was_submitted {
                    format!("[x] {}", solved.word.to_uppercase())
                } else {
                    solved.word.to_uppercase()
                }),
                TextFont {
                    font_size: FontSize::Px(18.0),
                    ..default()
                },
                TextColor::WHITE,
            ));
            button.spawn((
                Text::new(scoring.score_word(&solved.word).to_string()),
                TextFont {
                    font_size: FontSize::Px(17.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.82, 0.35)),
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use bevy::{
        input::{
            ButtonState,
            keyboard::{Key, KeyboardInput},
        },
        prelude::*,
    };
    #[test]
    fn search_filters_prefixes_and_resets_scroll() {
        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .add_systems(Update, super::search_solutions);
        let heading = app
            .world_mut()
            .spawn((super::SolutionSearch::default(), Text::default()))
            .id();
        let list = app
            .world_mut()
            .spawn((super::SolutionList, ScrollPosition::default()))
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
}
