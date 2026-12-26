// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

mod app;
mod audio;
mod board;
mod board_solver;
mod content;
mod flow;
mod game_setup;
pub mod handwriting;
mod hud;
mod match_plugin;
mod score_sheet;
mod solutions;

use bevy::prelude::*;

pub use app::{build_app, run};
pub use flow::{RoundScreen, Screen};
pub use match_plugin::{GameSet, MatchNotice, PlayerIntent};

use audio::GameAudioPlugin;
use board::BoardPlugin;
use content::ContentPlugin;
use flow::FlowPlugin;
use hud::HudPlugin;
use match_plugin::MatchPlugin;

pub struct WordGridGamePlugin;

impl Plugin for WordGridGamePlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(
            Update,
            (GameSet::Input, GameSet::Domain, GameSet::Presentation).chain(),
        )
        .add_plugins((
            ContentPlugin,
            FlowPlugin,
            MatchPlugin,
            BoardPlugin,
            HudPlugin,
            GameAudioPlugin,
        ));
    }
}
