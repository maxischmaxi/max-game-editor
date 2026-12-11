//! The sky of the open map: its panel and the time slider of the viewport.

use std::sync::Arc;

use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AssetRef, AuroraDef, BodyLight, BodyLightDef, BodyStyle, CloudPreset, CloudsDef, DayStyle,
    EntityId, MAX_SKY_BODIES, MAX_SKY_PARAMS, MAX_SKY_TEXTURES, MeteorsDef, NightStyle,
    ShaderParam, ShaderTexture, SkyBloomDef, SkyBodyDef, SkyBodyKind, SkyDef, SkyFogDef, SkyPreset,
    SkyProblem, SkyShaderDef, SkyTonemapping, is_directional,
};

use super::inspector::{choice, color_opaque, drag, fill, grid, pick_required, row};
use crate::{
    state::Editor,
    theme::{self, icon},
};

const SLIDER_WIDTH: f32 = 460.0;
const SLIDER_MARGIN: f32 = 12.0;
const TRACK_HEIGHT: f32 = 18.0;
/// Pieces the colors of the track are sampled in.
const TRACK_STEPS: usize = 96;

/// What the widgets need from the project while the sky is edited.
struct Catalog {
    shaders: Arc<Vec<String>>,
    images: Arc<Vec<String>>,
    /// Directional lights placed on the map.
    lights: Arc<Vec<(EntityId, String)>>,
}

/// The directional lights of the map, listed again only after an edit.
fn lights(ui: &egui::Ui, editor: &Editor) -> Arc<Vec<(EntityId, String)>> {
    type Kept = (u64, Arc<Vec<(EntityId, String)>>);
    let id = egui::Id::new("sky lights");
    let revision = editor.map().revision();
    if let Some((kept, lights)) = ui.data(|data| data.get_temp::<Kept>(id))
        && kept == revision
    {
        return lights;
    }
    let entities = editor.map().def.entities.iter();
    let lights: Vec<(EntityId, String)> = entities
        .filter(|entity| is_directional(&entity.components))
        .map(|entity| (entity.id, entity.name.clone()))
        .collect();
    let lights = Arc::new(lights);
    ui.data_mut(|data| data.insert_temp::<Kept>(id, (revision, lights.clone())));
    lights
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    if !editor.sky_allowed() {
        ui.add_space(8.0);
        ui.weak(match editor.active_prefab {
            Some(_) => "A sky belongs to a map, not to a prefab",
            None => "Only 3d maps have a sky",
        });
        return;
    }
    let Some(before) = editor.sky().cloned() else {
        ui.add_space(8.0);
        ui.weak("This map has no sky. Pick one to start from, everything can be changed later.");
        ui.add_space(6.0);
        for preset in SkyPreset::ALL {
            if fill(ui, egui::Button::new(preset.name())).clicked() {
                editor.create_sky(SkyDef::preset(preset));
            }
        }
        return;
    };

    let catalog = Catalog {
        shaders: editor.project.kinds.shaders.clone(),
        images: editor.project.kinds.images.clone(),
        lights: lights(ui, editor),
    };
    let problems = before.problems(&editor.map().def);
    let mut after = before.clone();
    // adding and removing gets its own undo step
    let mut whole = false;
    let mut remove = false;
    let mut preset = None;
    let mut template = false;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.menu_button(
                    theme::with_icon(icon::SPARKLE, "Preset", theme::TEXT),
                    |ui| {
                        for option in SkyPreset::ALL {
                            if ui.button(option.name()).clicked() {
                                preset = Some(option);
                                ui.close();
                            }
                        }
                    },
                );
                if theme::icon_button(ui, icon::TRASH, "Remove the sky from this map").clicked() {
                    remove = true;
                }
            });
            for problem in &problems {
                ui.colored_label(theme::WARN, problem_text(problem, &after));
            }

            theme::fold(
                ui,
                "sky cycle",
                "Time",
                |_| {},
                |ui| {
                    grid(ui, "cycle", |ui| {
                        row(ui, "start hour", |ui| hour(ui, &mut after.cycle.start_hour));
                        row(ui, "day in minutes", |ui| {
                            drag(ui, &mut after.cycle.day_minutes, 0.1, 0.0);
                        });
                        row(ui, "sunrise", |ui| hour(ui, &mut after.cycle.sunrise));
                        row(ui, "sunset", |ui| hour(ui, &mut after.cycle.sunset));
                    });
                    if ui
                        .button("Start at the time shown")
                        .on_hover_text("Takes the hour of the slider in the viewport")
                        .clicked()
                    {
                        after.cycle.start_hour = editor.sky_hour;
                    }
                },
            );

            theme::fold(
                ui,
                "sky day",
                "Day",
                |_| {},
                |ui| {
                    let day = &mut after.day;
                    grid(ui, "day", |ui| {
                        row(ui, "style", |ui| {
                            choice(ui, day_name(day.style), &mut day.style, || {
                                [
                                    DayStyle::Gradient,
                                    DayStyle::Scattering,
                                    DayStyle::Stylized,
                                    DayStyle::Alien,
                                ]
                                .map(|style| (day_name(style), style))
                                .to_vec()
                            });
                        });
                        row(ui, "zenith", |ui| color_opaque(ui, &mut day.zenith));
                        row(ui, "horizon", |ui| color_opaque(ui, &mut day.horizon));
                        row(ui, "ground", |ui| color_opaque(ui, &mut day.ground));
                        row(ui, "sunset", |ui| color_opaque(ui, &mut day.sunset_tint));
                        row(ui, "haze", |ui| unit(ui, &mut day.haze));
                        row(ui, "brightness", |ui| {
                            drag(ui, &mut day.brightness, 0.01, 0.0)
                        });
                    });
                },
            );

            theme::fold(
                ui,
                "sky night",
                "Night",
                |_| {},
                |ui| {
                    let night = &mut after.night;
                    grid(ui, "night", |ui| {
                        row(ui, "style", |ui| {
                            choice(ui, night_name(night.style), &mut night.style, || {
                                [
                                    NightStyle::Clear,
                                    NightStyle::MilkyWay,
                                    NightStyle::Universe,
                                    NightStyle::Stylized,
                                ]
                                .map(|style| (night_name(style), style))
                                .to_vec()
                            });
                        });
                        row(ui, "zenith", |ui| color_opaque(ui, &mut night.zenith));
                        row(ui, "horizon", |ui| color_opaque(ui, &mut night.horizon));
                        if matches!(night.style, NightStyle::MilkyWay | NightStyle::Universe) {
                            row(ui, "color a", |ui| color_opaque(ui, &mut night.tint_a));
                            row(ui, "color b", |ui| color_opaque(ui, &mut night.tint_b));
                            row(ui, "intensity", |ui| {
                                drag(ui, &mut night.intensity, 0.01, 0.0)
                            });
                            row(ui, "scale", |ui| drag(ui, &mut night.scale, 0.01, 0.05));
                            row(ui, "detail", |ui| unit(ui, &mut night.detail));
                            row(ui, "seed", |ui| seed(ui, &mut night.seed));
                            row(ui, "drift", |ui| drag(ui, &mut night.speed, 0.01, 0.0));
                            row(ui, "direction", |ui| degrees(ui, &mut night.direction));
                            row(ui, "parallax", |ui| {
                                drag(ui, &mut night.parallax, 0.01, 0.0)
                            });
                            row(ui, "turbulence", |ui| {
                                drag(ui, &mut night.turbulence, 0.01, 0.0)
                            });
                        }
                    });
                },
            );

            theme::fold(
                ui,
                "sky stars",
                "Stars",
                |_| {},
                |ui| {
                    let stars = &mut after.stars;
                    grid(ui, "stars", |ui| {
                        row(ui, "amount", |ui| unit(ui, &mut stars.density));
                        row(ui, "size", |ui| drag(ui, &mut stars.size, 0.01, 0.1));
                        row(ui, "size variation", |ui| {
                            unit(ui, &mut stars.size_variation)
                        });
                        row(ui, "brightness", |ui| {
                            drag(ui, &mut stars.brightness, 0.01, 0.0)
                        });
                        row(ui, "twinkle", |ui| unit(ui, &mut stars.twinkle));
                        row(ui, "color variation", |ui| {
                            unit(ui, &mut stars.color_variation)
                        });
                        row(ui, "seed", |ui| seed(ui, &mut stars.seed));
                    });
                },
            );

            whole |= bodies(ui, &mut after, &catalog);

            whole |= optional(
                ui,
                "Clouds",
                &mut after.clouds,
                |ui, clouds: &mut CloudsDef| {
                    // a preset sets everything at once, the sliders fine tune it
                    ui.horizontal_wrapped(|ui| {
                        for preset in CloudPreset::ALL {
                            if preset == CloudPreset::Clear {
                                continue;
                            }
                            if ui.small_button(preset.name()).clicked() {
                                *clouds = CloudsDef::preset(preset);
                            }
                        }
                    });
                    grid(ui, "clouds", |ui| {
                        row(ui, "coverage", |ui| unit(ui, &mut clouds.coverage));
                        row(ui, "softness", |ui| unit(ui, &mut clouds.softness));
                        row(ui, "darkness", |ui| unit(ui, &mut clouds.darkness));
                        row(ui, "detail", |ui| unit(ui, &mut clouds.detail));
                        row(ui, "stretch", |ui| unit(ui, &mut clouds.stretch));
                        row(ui, "scale", |ui| drag(ui, &mut clouds.scale, 0.01, 0.05));
                        row(ui, "speed", |ui| drag(ui, &mut clouds.speed, 0.01, 0.0));
                        row(ui, "direction", |ui| degrees(ui, &mut clouds.direction));
                        row(ui, "morph", |ui| drag(ui, &mut clouds.morph, 0.01, 0.0));
                        row(ui, "color", |ui| color_opaque(ui, &mut clouds.color));
                        row(ui, "shadows", |ui| unit(ui, &mut clouds.shadows));
                        row(ui, "shadow size", |ui| {
                            drag(ui, &mut clouds.shadow_size, 1.0, 10.0)
                        });
                        row(ui, "sun dimming", |ui| unit(ui, &mut clouds.sun_dimming));
                    });
                },
            );
            whole |= optional(
                ui,
                "Aurora",
                &mut after.aurora,
                |ui, aurora: &mut AuroraDef| {
                    grid(ui, "aurora", |ui| {
                        row(ui, "lower color", |ui| {
                            color_opaque(ui, &mut aurora.color_a)
                        });
                        row(ui, "upper color", |ui| {
                            color_opaque(ui, &mut aurora.color_b)
                        });
                        row(ui, "intensity", |ui| {
                            drag(ui, &mut aurora.intensity, 0.01, 0.0)
                        });
                        row(ui, "height", |ui| drag(ui, &mut aurora.height, 0.01, 0.1));
                        row(ui, "speed", |ui| drag(ui, &mut aurora.speed, 0.01, 0.0));
                        row(ui, "scale", |ui| drag(ui, &mut aurora.scale, 0.01, 0.05));
                        row(ui, "drift", |ui| drag(ui, &mut aurora.drift, 0.01, 0.0));
                        row(ui, "direction", |ui| degrees(ui, &mut aurora.direction));
                        row(ui, "shimmer", |ui| unit(ui, &mut aurora.shimmer));
                        row(ui, "pulse", |ui| unit(ui, &mut aurora.pulse));
                    });
                },
            );
            whole |= optional(
                ui,
                "Shooting stars",
                &mut after.meteors,
                |ui, meteors: &mut MeteorsDef| {
                    grid(ui, "meteors", |ui| {
                        row(ui, "per minute", |ui| drag(ui, &mut meteors.rate, 0.1, 0.0));
                        row(ui, "length", |ui| drag(ui, &mut meteors.length, 0.01, 0.05));
                        row(ui, "speed", |ui| drag(ui, &mut meteors.speed, 0.01, 0.05));
                        row(ui, "brightness", |ui| {
                            drag(ui, &mut meteors.brightness, 0.01, 0.0)
                        });
                    });
                },
            );
            whole |= optional(ui, "Fog", &mut after.fog, |ui, fog: &mut SkyFogDef| {
                grid(ui, "fog", |ui| {
                    row(ui, "follow horizon", |ui| {
                        theme::switch(ui, &mut fog.match_horizon);
                    });
                    if !fog.match_horizon {
                        row(ui, "day", |ui| color_opaque(ui, &mut fog.day_color));
                        row(ui, "sunset", |ui| color_opaque(ui, &mut fog.sunset_color));
                        row(ui, "night", |ui| color_opaque(ui, &mut fog.night_color));
                    }
                    row(ui, "sight by day", |ui| {
                        drag(ui, &mut fog.day_visibility, 1.0, 1.0)
                    });
                    row(ui, "sight by night", |ui| {
                        drag(ui, &mut fog.night_visibility, 1.0, 1.0);
                    });
                    row(ui, "sun glow", |ui| drag(ui, &mut fog.sun_glow, 0.1, 0.0));
                });
            });

            theme::fold(
                ui,
                "sky light",
                "Light",
                |_| {},
                |ui| {
                    let lighting = &mut after.lighting;
                    grid(ui, "lighting", |ui| {
                        row(ui, "ambient", |ui| {
                            theme::switch(ui, &mut lighting.drive_ambient);
                        });
                        if lighting.drive_ambient {
                            row(ui, "day", |ui| color_opaque(ui, &mut lighting.ambient_day));
                            row(ui, "day brightness", |ui| {
                                drag(ui, &mut lighting.ambient_day_brightness, 1.0, 0.0);
                            });
                            row(ui, "night", |ui| {
                                color_opaque(ui, &mut lighting.ambient_night)
                            });
                            row(ui, "night brightness", |ui| {
                                drag(ui, &mut lighting.ambient_night_brightness, 0.1, 0.0);
                            });
                            row(ui, "from the sky", |ui| {
                                theme::switch(ui, &mut lighting.sky_light).on_hover_text(
                                    "The ambient light comes from the colors of the sky and \
                                     is mirrored by what is smooth. Off it is the same from \
                                     everywhere.",
                                );
                            });
                        }
                        row(ui, "clear color", |ui| {
                            theme::switch(ui, &mut lighting.drive_clear_color);
                        });
                    });
                },
            );

            theme::fold(
                ui,
                "sky camera",
                "Camera",
                |_| {},
                |ui| {
                    let camera = &mut after.camera;
                    grid(ui, "camera", |ui| {
                        row(ui, "hdr", |ui| {
                            theme::switch(ui, &mut camera.hdr);
                        });
                        row(ui, "tonemapping", |ui| {
                            let current = tonemapping_name(camera.tonemapping);
                            choice(ui, current, &mut camera.tonemapping, || {
                                [
                                    SkyTonemapping::Keep,
                                    SkyTonemapping::AcesFitted,
                                    SkyTonemapping::AgX,
                                    SkyTonemapping::TonyMcMapface,
                                ]
                                .map(|mapping| (tonemapping_name(mapping), mapping))
                                .to_vec()
                            });
                        });
                        row(ui, "bloom", |ui| {
                            let mut on = camera.bloom.is_some();
                            if theme::switch(ui, &mut on).changed() {
                                camera.bloom = on.then(SkyBloomDef::default);
                                whole = true;
                            }
                        });
                        if let Some(bloom) = &mut camera.bloom {
                            row(ui, "bloom intensity", |ui| unit(ui, &mut bloom.intensity));
                            row(ui, "bloom threshold", |ui| {
                                drag(ui, &mut bloom.threshold, 0.01, 0.0)
                            });
                        }
                    });
                    ui.weak("Applies to the cameras of the game that follow the sky");
                },
            );

            whole |= shader(ui, &mut after, &catalog, &mut template);
        });

    if template {
        match editor.project.add_sky_shader() {
            Ok(shader) => {
                after.shader = Some(SkyShaderDef {
                    shader,
                    params: Vec::new(),
                    textures: Vec::new(),
                });
                whole = true;
            }
            Err(error) => editor.status = format!("could not create shader: {error}"),
        }
    }

    if remove {
        editor.set_sky(None, false);
    } else if let Some(preset) = preset {
        let mut sky = SkyDef::preset(preset);
        // placed lights stay with the bodies they belonged to
        for (body, old) in sky.bodies.iter_mut().zip(&before.bodies) {
            if body.kind() == old.kind() && matches!(old.light, BodyLight::Linked { .. }) {
                body.light = old.light;
            }
        }
        editor.set_sky(Some(sky), false);
    } else if after != before {
        editor.set_sky(Some(after), !whole);
    }
}

/// Suns and moons, returns true if one was added or removed.
fn bodies(ui: &mut egui::Ui, sky: &mut SkyDef, catalog: &Catalog) -> bool {
    let mut whole = false;
    let mut removed = None;
    theme::section(ui, "Suns and moons");
    for (index, body) in sky.bodies.iter_mut().enumerate() {
        let title = match body.name.is_empty() {
            true => format!("body {}", index + 1),
            false => body.name.clone(),
        };
        let trailing = |ui: &mut egui::Ui| {
            if theme::icon_button(ui, icon::TRASH, "Remove").clicked() {
                removed = Some(index);
            }
        };
        theme::fold(ui, ("sky body", index), &title, trailing, |ui| {
            // the dropdowns of two bodies must not share an id
            ui.push_id(index, |ui| {
                let kind = body.kind();
                grid(ui, "body", |ui| {
                    row(ui, "name", |ui| {
                        fill(ui, egui::TextEdit::singleline(&mut body.name));
                    });
                    row(ui, "look", |ui| {
                        choice(ui, body_name(body.style), &mut body.style, || match kind {
                            SkyBodyKind::Sun => BodyStyle::SUNS
                                .map(|style| (body_name(style), style))
                                .to_vec(),
                            SkyBodyKind::Moon => BodyStyle::MOONS
                                .map(|style| (body_name(style), style))
                                .to_vec(),
                        });
                    });
                    row(ui, "color", |ui| color_opaque(ui, &mut body.color));
                    row(ui, "size", |ui| {
                        let mut angle = body.size.to_degrees();
                        let widget = DragValue::new(&mut angle)
                            .speed(0.02)
                            .range(0.05..=45.0)
                            .suffix("°");
                        if fill(ui, widget).changed() {
                            body.size = angle.to_radians();
                        }
                    });
                    row(ui, "glow", |ui| drag(ui, &mut body.glow, 0.01, 0.0));
                    row(ui, "brightness", |ui| {
                        drag(ui, &mut body.intensity, 0.01, 0.0)
                    });
                    row(ui, "tilt", |ui| degrees(ui, &mut body.orbit.tilt));
                    row(ui, "heading", |ui| degrees(ui, &mut body.orbit.heading));
                    row(ui, "offset", |ui| {
                        fill(ui, DragValue::new(&mut body.orbit.offset).speed(0.002));
                    });
                    if kind == SkyBodyKind::Moon {
                        row(ui, "round in days", |ui| {
                            drag(ui, &mut body.orbit.period_days, 0.1, 0.0);
                        });
                        row(ui, "phase in days", |ui| {
                            drag(ui, &mut body.phase.period_days, 0.1, 0.0);
                        });
                        row(ui, "phase at start", |ui| unit(ui, &mut body.phase.start));
                    }
                });
                whole |= light(ui, body, catalog);
            });
        });
    }
    if let Some(index) = removed {
        sky.bodies.remove(index);
        whole = true;
    }
    ui.add_space(4.0);
    ui.add_enabled_ui(sky.bodies.len() < MAX_SKY_BODIES, |ui| {
        ui.horizontal(|ui| {
            if ui
                .button(theme::with_icon(icon::SUN, "Sun", theme::TEXT))
                .clicked()
            {
                let mut sun = SkyBodyDef::sun();
                // a second sun does not sit on top of the first
                sun.orbit.offset = 0.04 * sky.bodies.len() as f32;
                sun.name = format!("sun {}", count(sky, SkyBodyKind::Sun) + 1);
                sky.bodies.push(sun);
                whole = true;
            }
            if ui
                .button(theme::with_icon(icon::MOON, "Moon", theme::TEXT))
                .clicked()
            {
                let mut moon = SkyBodyDef::moon();
                moon.orbit.offset += 0.07 * count(sky, SkyBodyKind::Moon) as f32;
                moon.name = format!("moon {}", count(sky, SkyBodyKind::Moon) + 1);
                sky.bodies.push(moon);
                whole = true;
            }
        });
    });
    whole
}

fn count(sky: &SkyDef, kind: SkyBodyKind) -> usize {
    sky.bodies.iter().filter(|body| body.kind() == kind).count()
}

/// What a body lights the map with, returns true if the kind of light changed.
fn light(ui: &mut egui::Ui, body: &mut SkyBodyDef, catalog: &Catalog) -> bool {
    let before = std::mem::discriminant(&body.light);
    grid(ui, "light", |ui| {
        row(ui, "light", |ui| {
            let current = match body.light {
                BodyLight::None => "None",
                BodyLight::Own(_) => "Own",
                BodyLight::Linked { .. } => "Placed light",
            };
            let first = catalog.lights.first().map(|light| light.0);
            choice(ui, current, &mut body.light, || {
                let mut options = vec![
                    ("None", BodyLight::None),
                    ("Own", BodyLight::Own(BodyLightDef::default())),
                ];
                if let Some(entity) = first {
                    options.push((
                        "Placed light",
                        BodyLight::Linked {
                            entity,
                            dim: true,
                            tint: true,
                        },
                    ));
                }
                options
            });
        });
        match &mut body.light {
            BodyLight::None => {}
            BodyLight::Own(own) => {
                row(ui, "illuminance", |ui| {
                    drag(ui, &mut own.illuminance, 10.0, 0.0)
                });
                row(ui, "light color", |ui| color_opaque(ui, &mut own.color));
                row(ui, "shadows", |ui| {
                    theme::switch(ui, &mut own.shadows);
                });
            }
            BodyLight::Linked { entity, dim, tint } => {
                row(ui, "entity", |ui| {
                    let name = |id: EntityId| {
                        catalog
                            .lights
                            .iter()
                            .find(|light| light.0 == id)
                            .map_or("missing", |light| light.1.as_str())
                    };
                    egui::ComboBox::from_id_salt("linked light")
                        .selected_text(name(*entity))
                        .show_ui(ui, |ui| {
                            for (id, label) in catalog.lights.iter() {
                                if ui.selectable_label(id == entity, label).clicked() {
                                    *entity = *id;
                                }
                            }
                        });
                });
                row(ui, "dim at the horizon", |ui| {
                    theme::switch(ui, dim);
                });
                row(ui, "tint when low", |ui| {
                    theme::switch(ui, tint);
                });
            }
        }
    });
    std::mem::discriminant(&body.light) != before
}

/// A shader of the project drawing the sky, returns true if slots changed.
fn shader(ui: &mut egui::Ui, sky: &mut SkyDef, catalog: &Catalog, template: &mut bool) -> bool {
    let mut whole = false;
    theme::fold(
        ui,
        "sky shader",
        "Custom shader",
        |_| {},
        |ui| {
            let mut on = sky.shader.is_some();
            let enabled = on || !catalog.shaders.is_empty();
            if ui
                .add_enabled_ui(enabled, |ui| {
                    theme::labeled_switch(ui, &mut on, "draw the sky with a shader")
                })
                .inner
                .changed()
            {
                sky.shader = on.then(|| SkyShaderDef {
                    shader: AssetRef::new(&catalog.shaders[0]),
                    params: Vec::new(),
                    textures: Vec::new(),
                });
                whole = true;
            }
            if ui
                .button("New from template")
                .on_hover_text("Writes a shader file to start from and uses it")
                .clicked()
            {
                *template = true;
            }
            let Some(custom) = &mut sky.shader else {
                ui.weak("The shader gets everything set up here and replaces how it is drawn");
                return;
            };
            let shaders: Vec<&str> = catalog.shaders.iter().map(String::as_str).collect();
            let images: Vec<&str> = catalog.images.iter().map(String::as_str).collect();
            grid(ui, "shader", |ui| {
                row(ui, "file", |ui| {
                    pick_required(ui, "sky shader file", &mut custom.shader, &shaders);
                });
            });

            theme::section(ui, "Values");
            let mut removed = None;
            for (index, param) in custom.params.iter_mut().enumerate() {
                ui.push_id(("param", index), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut param.name).desired_width(80.0));
                        for part in param.value.as_mut() {
                            ui.add(DragValue::new(part).speed(0.01));
                        }
                        if theme::icon_button(ui, icon::TRASH, "Remove").clicked() {
                            removed = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = removed {
                custom.params.remove(index);
                whole = true;
            }
            let room = custom.params.len() < MAX_SKY_PARAMS;
            if ui
                .add_enabled(room, egui::Button::new("Add value"))
                .clicked()
            {
                custom.params.push(ShaderParam {
                    name: format!("param {}", custom.params.len()),
                    value: Default::default(),
                });
                whole = true;
            }

            theme::section(ui, "Textures");
            let mut removed = None;
            for (index, slot) in custom.textures.iter_mut().enumerate() {
                ui.push_id(("texture", index), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("texture_{index}"));
                        if theme::icon_button(ui, icon::TRASH, "Remove").clicked() {
                            removed = Some(index);
                        }
                        pick_required(ui, "sky texture", &mut slot.texture, &images);
                    });
                });
            }
            if let Some(index) = removed {
                custom.textures.remove(index);
                whole = true;
            }
            let room = custom.textures.len() < MAX_SKY_TEXTURES && !images.is_empty();
            if ui
                .add_enabled(room, egui::Button::new("Add texture"))
                .clicked()
            {
                custom.textures.push(ShaderTexture {
                    name: format!("texture_{}", custom.textures.len()),
                    texture: AssetRef::new(images[0]),
                    data: false,
                });
                whole = true;
            }
        },
    );
    whole
}

/// A part of the sky that can be left out, returns true if it was switched.
fn optional<T: Default>(
    ui: &mut egui::Ui,
    title: &str,
    value: &mut Option<T>,
    body: impl FnOnce(&mut egui::Ui, &mut T),
) -> bool {
    let mut on = value.is_some();
    let mut switched = false;
    let trailing = |ui: &mut egui::Ui| {
        switched = theme::switch(ui, &mut on).changed();
    };
    let mut shown = value.take();
    theme::fold(
        ui,
        ("sky part", title),
        title,
        trailing,
        |ui| match &mut shown {
            Some(part) => body(ui, part),
            None => {
                ui.weak("Off");
            }
        },
    );
    *value = match (switched, on) {
        (true, true) => Some(T::default()),
        (true, false) => None,
        (false, _) => shown,
    };
    switched
}

fn unit(ui: &mut egui::Ui, value: &mut f32) {
    fill(ui, DragValue::new(value).speed(0.005).range(0.0..=1.0));
}

fn hour(ui: &mut egui::Ui, value: &mut f32) {
    fill(
        ui,
        DragValue::new(value)
            .speed(0.05)
            .range(0.0..=24.0)
            .suffix(" h"),
    );
}

fn seed(ui: &mut egui::Ui, value: &mut u32) {
    fill(ui, DragValue::new(value).speed(1.0));
}

fn degrees(ui: &mut egui::Ui, radians: &mut f32) {
    let mut angle = radians.to_degrees();
    if fill(ui, DragValue::new(&mut angle).speed(0.5).suffix("°")).changed() {
        *radians = angle.to_radians();
    }
}

/// A problem of a sky in words.
pub fn problem_text(problem: &SkyProblem, sky: &SkyDef) -> String {
    let name = |index: usize| {
        sky.bodies
            .get(index)
            .map(|body| body.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("body {}", index + 1))
    };
    match problem {
        SkyProblem::TooManyBodies => {
            format!("Only the first {MAX_SKY_BODIES} suns and moons are drawn")
        }
        SkyProblem::MissingLight(index) => {
            format!("The light of {} is gone from the map", name(*index))
        }
        SkyProblem::NotDirectional(index) => {
            format!("The light of {} is not a directional light", name(*index))
        }
        SkyProblem::SharedLight(index) => {
            format!("{} moves a light another body already moves", name(*index))
        }
    }
}

fn day_name(style: DayStyle) -> &'static str {
    match style {
        DayStyle::Gradient => "Gradient",
        DayStyle::Scattering => "Atmosphere",
        DayStyle::Stylized => "Stylized",
        DayStyle::Alien => "Alien",
    }
}

fn night_name(style: NightStyle) -> &'static str {
    match style {
        NightStyle::Clear => "Clear",
        NightStyle::MilkyWay => "Milky way",
        NightStyle::Universe => "Universe",
        NightStyle::Stylized => "Stylized",
    }
}

fn body_name(style: BodyStyle) -> &'static str {
    match style {
        BodyStyle::SunDisc => "Disc",
        BodyStyle::SunSoft => "Soft glow",
        BodyStyle::SunStylized => "Stylized",
        BodyStyle::SunGiantRed => "Red giant",
        BodyStyle::SunBlueDwarf => "Blue dwarf",
        BodyStyle::MoonRealistic => "Realistic",
        BodyStyle::MoonCratered => "Cratered",
        BodyStyle::MoonIce => "Ice",
        BodyStyle::MoonBlood => "Blood",
        BodyStyle::MoonRinged => "Ringed",
        BodyStyle::MoonStylized => "Crescent",
    }
}

fn tonemapping_name(mapping: SkyTonemapping) -> &'static str {
    match mapping {
        SkyTonemapping::Keep => "Keep",
        SkyTonemapping::AcesFitted => "ACES",
        SkyTonemapping::AgX => "AgX",
        SkyTonemapping::TonyMcMapface => "Tony McMapface",
    }
}

/// Slider at the top of the viewport that moves the map through its day.
pub fn time_slider(ctx: &egui::Context, viewport: egui::Rect, editor: &mut Editor) {
    let width = (viewport.width() - 2.0 * SLIDER_MARGIN).min(SLIDER_WIDTH);
    if width < 200.0 {
        return;
    }
    let Some(sky) = editor.sky() else {
        return;
    };
    let state = sky.sample(editor.sky_hour, editor.sky_day as f32);
    let colors = track_colors(ctx, sky);
    let area = egui::Area::new(egui::Id::new("sky time"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(viewport.center_top() + egui::vec2(0.0, SLIDER_MARGIN))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(theme::RADIUS))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    ui.horizontal(|ui| {
                        let symbol = match editor.sky_playing {
                            true => icon::PAUSE,
                            false => icon::PLAY,
                        };
                        let tip = "Run through the day";
                        theme::icon_toggle(ui, &mut editor.sky_playing, symbol, tip);
                        let whole = editor.sky_hour.floor();
                        let minutes = ((editor.sky_hour - whole) * 60.0).floor();
                        // widths that change would move the track under the pointer
                        steady(ui, 42.0, |ui| {
                            ui.label(theme::strong(format!("{whole:02.0}:{minutes:02.0}")));
                        });
                        let text = match (state.day_factor, state.twilight) {
                            (_, twilight) if twilight > 0.25 => "twilight",
                            (day, _) if day > 0.5 => "day",
                            _ => "night",
                        };
                        steady(ui, 56.0, |ui| {
                            ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
                        });
                        if let Some(picked) = track(ui, &colors, editor.sky_hour) {
                            editor.sky_hour = picked;
                            editor.sky_playing = false;
                        }
                    });
                });
        });
    // the camera stays put while the slider is used
    if area.response.contains_pointer() || area.response.dragged() {
        editor.viewport_hovered = false;
    }
}

/// Colors of the track and the sky they were made for.
#[derive(Clone, Default)]
struct TrackColors {
    sky: Option<SkyDef>,
    colors: std::sync::Arc<[egui::Color32]>,
}

/// The colors of the day of `sky`, only worked out again when the sky changed.
fn track_colors(ctx: &egui::Context, sky: &SkyDef) -> std::sync::Arc<[egui::Color32]> {
    ctx.data_mut(|data| {
        let cache = data.get_temp_mut_or_default::<TrackColors>(egui::Id::new("sky track"));
        if cache.sky.as_ref() != Some(sky) {
            let shade = |color: mge_format::Rgba| {
                let [r, g, b, _] = color.0;
                egui::Color32::from(egui::Rgba::from_rgb(r, g, b))
            };
            let night = egui::Color32::from_rgb(16, 20, 44);
            cache.colors = (0..TRACK_STEPS)
                .map(|index| {
                    let at = (index as f32 + 0.5) / TRACK_STEPS as f32 * 24.0;
                    let state = sky.sample(at, 0.0);
                    let day = night.lerp_to_gamma(shade(sky.day.horizon), state.day_factor);
                    day.lerp_to_gamma(shade(sky.day.sunset_tint), state.twilight * 0.8)
                })
                .collect();
            cache.sky = Some(sky.clone());
        }
        cache.colors.clone()
    })
}

/// The day laid out in the colors of its sky, returns the hour that was picked.
/// A place of a fixed width, whatever is shown in it.
fn steady(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_width(width);
        ui.set_max_width(width);
        add(ui);
    });
}

fn track(ui: &mut egui::Ui, colors: &[egui::Color32], hour: f32) -> Option<f32> {
    let size = egui::vec2(ui.available_width(), TRACK_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(rect);
    let step = rect.width() / colors.len().max(1) as f32;
    for (index, &fill) in colors.iter().enumerate() {
        let left = rect.left() + index as f32 * step;
        let piece = egui::Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(left + step + 0.5, rect.bottom()),
        );
        painter.rect_filled(piece, 0.0, fill);
    }
    for mark in [6.0, 12.0, 18.0] {
        let x = rect.left() + rect.width() * mark / 24.0;
        let line = egui::Stroke::new(1.0, egui::Color32::from_black_alpha(70));
        painter.vline(x, rect.y_range(), line);
    }
    let x = rect.left() + rect.width() * (hour / 24.0).clamp(0.0, 1.0);
    painter.vline(x, rect.y_range(), egui::Stroke::new(3.0, theme::BG));
    painter.vline(
        x,
        rect.y_range(),
        egui::Stroke::new(1.5, theme::TEXT_STRONG),
    );
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(2),
        egui::Stroke::new(1.0, theme::BORDER),
        egui::StrokeKind::Inside,
    );
    // dragged from far away the hour follows the pointer in finer steps
    let store = egui::Id::new("sky track scrub");
    if !response.is_pointer_button_down_on() {
        ui.data_mut(|data| data.remove::<f32>(store));
        return None;
    }
    let at = response.interact_pointer_pos()?;
    let away = (rect.top() - at.y).max(at.y - rect.bottom()).max(0.0);
    let factor = theme::scrub_factor(away);
    let travel = ui.input(|input| input.pointer.delta().x) / rect.width() * factor;
    let fine = ui.data(|data| data.get_temp::<f32>(store));
    let share = match fine {
        Some(share) => share + travel,
        None if factor < 1.0 => hour / 24.0 + travel,
        None => (at.x - rect.left()) / rect.width(),
    }
    .clamp(0.0, 1.0);
    if fine.is_some() || factor < 1.0 {
        ui.data_mut(|data| data.insert_temp(store, share));
    }
    // 24 would wrap to midnight of the next day
    Some((share * 24.0).min(23.999))
}
