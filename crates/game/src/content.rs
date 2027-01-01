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
    pub environment: EnvironmentMapLight,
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
        color: texture("textures/wood010/color.jpg", true),
        normal: texture("textures/wood010/normal.jpg", false),
        roughness: texture("textures/wood010/roughness.jpg", false),
    }
}

fn load_environment(asset_server: &AssetServer) -> EnvironmentMapLight {
    EnvironmentMapLight {
        diffuse_map: asset_server.load("environments/indoor013/diffuse.ktx2"),
        specular_map: asset_server.load("environments/indoor013/specular.ktx2"),
        intensity: 3_500.0,
        ..default()
    }
}

fn load_content(mut commands: Commands, asset_server: Res<AssetServer>) {
    commands.insert_resource(ContentCatalog {
        table: load_table(&asset_server),
        environment: load_environment(&asset_server),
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

    fn image_app() -> App {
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

        app
    }

    fn wait_for_image<'a>(app: &'a mut App, handle: &Handle<Image>) -> &'a Image {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.world().resource::<Assets<Image>>().contains(handle) {
            app.update();
            assert!(Instant::now() < deadline, "failed to load {handle:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
        app.world().resource::<Assets<Image>>().get(handle).unwrap()
    }

    #[test]
    fn table_textures_load_with_expected_color_spaces() {
        let mut app = image_app();
        let table = load_table(app.world().resource::<AssetServer>());
        for (handle, srgb) in [
            (table.color, true),
            (table.normal, false),
            (table.roughness, false),
        ] {
            let image = wait_for_image(&mut app, &handle);
            assert_eq!(image.texture_descriptor.format.is_srgb(), srgb);
            assert_eq!(image.width(), image.height());
        }
    }

    #[test]
    fn room_lighting_loads_as_hdr_cubemaps() {
        use bevy::render::render_resource::{TextureFormat, TextureViewDimension};

        let mut app = image_app();
        let room = load_environment(app.world().resource::<AssetServer>());
        for (handle, levels) in [(room.diffuse_map, 1), (room.specular_map, 9)] {
            let image = wait_for_image(&mut app, &handle);
            let desc = &image.texture_descriptor;
            assert_eq!(desc.format, TextureFormat::Rgba16Float);
            assert_eq!(desc.size.depth_or_array_layers, 6);
            assert_eq!(desc.mip_level_count, levels);
            assert_eq!(
                image.texture_view_descriptor.as_ref().unwrap().dimension,
                Some(TextureViewDimension::Cube)
            );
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
