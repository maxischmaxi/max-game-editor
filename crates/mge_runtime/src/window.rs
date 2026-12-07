//! The icon of the window, a picture of the project.

use bevy::ecs::system::NonSendMarker;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy::winit::WINIT_WINDOWS;

/// Sets the icon of the primary window from a square picture.
#[derive(Debug, Clone)]
pub struct WindowIconPlugin {
    pub path: &'static str,
}

impl Default for WindowIconPlugin {
    fn default() -> Self {
        Self {
            path: "project://icon.png",
        }
    }
}

#[derive(Resource)]
struct Wanted {
    path: &'static str,
    handle: Option<Handle<Image>>,
    done: bool,
}

impl Plugin for WindowIconPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Wanted {
            path: self.path,
            handle: None,
            done: false,
        })
        .add_systems(Update, set_icon.run_if(|wanted: Res<Wanted>| !wanted.done));
    }
}

/// The pixels of a picture as winit wants them.
fn rgba(image: &Image) -> Option<(Vec<u8>, u32, u32)> {
    let dynamic = image.clone().try_into_dynamic().ok()?;
    let pixels = dynamic.into_rgba8();
    let (width, height) = pixels.dimensions();
    Some((pixels.into_raw(), width, height))
}

fn set_icon(
    mut wanted: ResMut<Wanted>,
    server: Res<AssetServer>,
    images: Res<Assets<Image>>,
    window: Query<Entity, With<PrimaryWindow>>,
    launch: Option<Res<crate::launch::Launch>>,
    // winit windows are only touched on the main thread
    _main_thread: NonSendMarker,
) {
    let path = wanted.path;
    // asking for a picture the project does not have would log an error
    let project = launch.as_ref().and_then(|launch| launch.project.as_deref());
    let source = format!("{}://", crate::launch::SOURCE);
    if wanted.handle.is_none()
        && launch.is_some()
        && let Some(file) = path.strip_prefix(&source)
        && !project.is_some_and(|project| project.join(file).is_file())
    {
        wanted.done = true;
        return;
    }
    let handle = wanted
        .handle
        .get_or_insert_with(|| server.load(path))
        .clone();
    if server.load_state(&handle).is_failed() {
        // a project without an icon keeps the one of the system
        wanted.done = true;
        return;
    }
    let (Some(image), Ok(window)) = (images.get(&handle), window.single()) else {
        return;
    };
    let Some((pixels, width, height)) = rgba(image) else {
        warn!("the window icon {path} is not a picture that can be shown");
        wanted.done = true;
        return;
    };
    WINIT_WINDOWS.with_borrow(|windows| {
        let Some(winit) = windows.get_window(window) else {
            return;
        };
        match winit::window::Icon::from_rgba(pixels, width, height) {
            Ok(icon) => winit.set_window_icon(Some(icon)),
            Err(error) => warn!("the window icon {path} could not be set: {error}"),
        }
        wanted.done = true;
    });
}

#[cfg(test)]
mod tests {
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    use super::*;

    #[test]
    fn a_picture_becomes_pixels() {
        let size = Extent3d {
            width: 2,
            height: 1,
            depth_or_array_layers: 1,
        };
        let image = Image::new(
            size,
            TextureDimension::D2,
            vec![255, 0, 0, 255, 0, 255, 0, 128],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        let (pixels, width, height) = rgba(&image).unwrap();
        assert_eq!((width, height), (2, 1));
        assert_eq!(pixels, [255, 0, 0, 255, 0, 255, 0, 128]);
    }
}
