// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Michael Dermksian

use bevy::asset::{AssetLoader, LoadContext, io::Reader};
use bevy::image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use word_grid_game_core::{CubeSet, Dictionary, GameRules};

#[derive(Asset, TypePath, Debug)]
pub(crate) struct DictionaryAsset(pub Dictionary);

#[derive(Default, TypePath)]
struct DictionaryAssetLoader;

impl AssetLoader for DictionaryAssetLoader {
    type Asset = DictionaryAsset;
    type Settings = ();
    type Error = std::io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &Self::Settings,
        _load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Dictionary::from_bytes(&bytes).map(DictionaryAsset)
    }

    fn extensions(&self) -> &[&str] {
        &["txt"]
    }
}

#[derive(Default)]
pub(crate) struct TableTextures {
    pub color: Handle<Image>,
    pub normal: Handle<Image>,
    pub roughness: Handle<Image>,
}

#[derive(Resource)]
pub(crate) struct ContentCatalog {
    pub rules: GameRules,
    pub dictionary: Handle<DictionaryAsset>,
    pub cube_scene: Handle<WorldAsset>,
    pub table: TableTextures,
}

pub struct ContentPlugin;

impl Plugin for ContentPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<DictionaryAsset>()
            .init_asset_loader::<DictionaryAssetLoader>()
            .add_systems(Startup, load_content);
    }
}

fn load_table(asset_server: &AssetServer) -> TableTextures {
    let texture = |path: &'static str, is_srgb: bool| {
        asset_server
            .load_builder()
            .with_settings(move |settings: &mut ImageLoaderSettings| {
                settings.is_srgb = is_srgb;
                settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                    address_mode_u: ImageAddressMode::Repeat,
                    address_mode_v: ImageAddressMode::Repeat,
                    ..ImageSamplerDescriptor::linear()
                });
            })
            .load(path)
    };

    TableTextures {
        color: texture("textures/wood095/color.jpg", true),
        normal: texture("textures/wood095/normal.jpg", false),
        roughness: texture("textures/wood095/roughness.jpg", false),
    }
}

fn load_content(mut commands: Commands, asset_server: Res<AssetServer>) {
    commands.insert_resource(ContentCatalog {
        table: load_table(&asset_server),
        rules: GameRules::normal(CubeSet::standard_new()).expect("built-in Normal rules are valid"),
        dictionary: asset_server.load("dictionaries/twl06.txt"),
        cube_scene: asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/game_cube.glb")),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::image::{CompressedImageFormats, ImageLoader};
    use std::time::{Duration, Instant};

    #[test]
    fn table_textures_load_with_expected_color_spaces() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin {
                file_path: concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets").into(),
                ..default()
            },
        ))
        .init_asset::<Image>()
        .register_asset_loader(ImageLoader::new(CompressedImageFormats::empty()));

        let table = load_table(app.world().resource::<AssetServer>());
        let deadline = Instant::now() + Duration::from_secs(5);
        for (handle, srgb) in [
            (table.color, true),
            (table.normal, false),
            (table.roughness, false),
        ] {
            loop {
                app.update();
                if let Some(image) = app.world().resource::<Assets<Image>>().get(&handle) {
                    assert_eq!(image.texture_descriptor.format.is_srgb(), srgb);
                    assert_eq!(image.width(), 2 * image.height());
                    break;
                }
                assert!(Instant::now() < deadline, "failed to load {handle:?}");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn bundled_dictionary_is_platform_neutral_text() {
        let dictionary =
            Dictionary::from_bytes(include_bytes!("../../../assets/dictionaries/twl06.txt"))
                .unwrap();
        assert!(dictionary.is_word_valid("word"));
    }
}
