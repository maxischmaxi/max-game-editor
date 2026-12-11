//! Editor state: the open project, selection and all document mutations.

use std::collections::{BTreeSet, HashMap, HashSet};

use bevy::prelude::*;
use bevy_egui::egui;
use mge_format::{
    AssetRef, BodyLight, CameraDef, ColliderDef, ComponentDef, DepthOfFieldDef, EntityDef,
    EntityId, MapKind, MapSettings, MaterialDef, PrefabInstanceDef, SkyBodyKind, SkyDef,
    TerrainDef, TileInk, TilemapLayerDef, WorldDef, next_entity_id,
};
use mge_runtime::terrain::{TerrainField, brush};
use mge_runtime::with_overrides;

use crate::{
    anim::AnimState,
    collider::ColliderState,
    history::{Again, Edit, Named, ProjectEdit, ProjectHistory},
    import_plan::Plan,
    lod::LodState,
    project::{Disk, MapDoc, Project},
    settings::Settings,
    terraform::Terraform,
    workspace::Workspace,
};

/// What the preview has to do to match the document again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Sync {
    #[default]
    None,
    /// Only transforms changed, patch the spawned entities.
    Transforms,
    /// Only tiles changed, patch the spawned tile layers.
    Tiles,
    /// Single entities changed in ways that need no respawn.
    Entities,
    /// Single entities have to be spawned again, the rest of the map stays.
    Respawn,
    /// Respawn the map.
    Rebuild,
}

/// How the brush puts tiles on a layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TileTool {
    /// Every cell the cursor passes while the button is held.
    Pen,
    /// The cells between where the button went down and where it came up.
    Rectangle,
    /// The cells joined to the clicked one that hold the same tile.
    Fill,
}

/// Tileset of the selected tile layer in a form egui can draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub texture: egui::TextureId,
    pub image_size: UVec2,
}

/// How the graph of the selected material is looked at.
#[derive(Default)]
pub struct MaterialGraphView {
    /// How far the graph is moved in its panel.
    pub pan: bevy::math::Vec2,
    pub picked: Option<u32>,
    /// A node being dragged and how far, written to the file when let go.
    pub moving: Option<(u32, bevy::math::Vec2)>,
    /// An output a link is being drawn from.
    pub linking: Option<(u32, u8)>,
}

#[derive(Resource)]
pub struct Editor {
    pub project: Project,
    pub active_map: usize,
    /// Prefab that is edited instead of the active map.
    pub active_prefab: Option<usize>,
    /// Maps shown next to the open one, by their place in the project. They
    /// are looked at only, and forgotten when the editor closes.
    pub shown_maps: BTreeSet<usize>,
    /// Draws the squares the game streams the scenery of the map in.
    pub show_cells: bool,
    pub show_colliders: bool,
    /// Whether placed particle emitters play in the viewport.
    pub show_effects: bool,
    /// Whether path followers move in the viewport.
    pub animate_paths: bool,
    /// The path whose points are edited in the viewport.
    pub path_edit: Option<crate::path_edit::PathEdit>,
    /// Tints every model in the viewport by the detail level it is drawn with.
    pub show_lod: bool,
    /// Looks through the selected camera's lens: its depth of field and field of view.
    pub preview_dof: bool,
    /// Fog, hdr and bloom of the sky in the viewport.
    pub sky_effects: bool,
    /// What the brush places, `None` while tiles are not painted.
    pub tile_brush: Option<TileInk>,
    pub tile_tool: TileTool,
    /// Corners of the rectangle being dragged in tile cells.
    pub tile_drag: Option<(IVec2, IVec2)>,
    pub palette: Option<Palette>,
    pub selection: Option<EntityId>,
    /// Entities picked along with the selection, only valid while it is one of them.
    pub picked: BTreeSet<EntityId>,
    /// The rectangle dragged in the viewport to select what is in it, in
    /// points of the window.
    pub box_select: Option<(Vec2, Vec2)>,
    pub outline: Outline,
    pub sync: Sync,
    /// Entities the preview patches in place on `Sync::Entities`.
    pub patched: Vec<EntityId>,
    /// Entities the preview spawns again on `Sync::Respawn`.
    pub respawned: Vec<EntityId>,
    /// Tile cells the preview has to take over from the document.
    pub tile_cells: Vec<(EntityId, IVec2)>,
    /// The terrain of the preview has to be set up again, its tiles stay.
    pub terrain_changed: bool,
    /// The sky of the preview has to follow the document.
    pub sky_changed: bool,
    /// The sea of the preview has to follow the document.
    pub sea_changed: bool,
    /// Hour the viewport shows the sky at, not part of the document.
    pub sky_hour: f32,
    /// Day the viewport shows the sky at, moves the moons and their phases.
    pub sky_day: u32,
    /// The clock of the viewport runs.
    pub sky_playing: bool,
    pub workspace: Workspace,
    pub terraform: Terraform,
    /// A landscape a thread is working out.
    pub generating: Option<crate::terraform::Generating>,
    /// A heightmap a thread reads or writes.
    pub heightmap: Option<crate::terraform::HeightmapWork>,
    pub collider: ColliderState,
    pub anim: AnimState,
    pub data: crate::table_edit::DataState,
    pub behavior: crate::behavior_graph::BehaviorState,
    pub material_graph: MaterialGraphView,
    pub ui_edit: crate::ui_edit::UiEdit,
    pub vfx: crate::vfx_edit::VfxEdit,
    pub sheet: crate::sheet_edit::SheetEdit,
    pub ui_stage: crate::ui_stage::Shown,
    pub nav: crate::nav::NavState,
    pub lod: LodState,
    /// Collider component of the selection that the gizmo moves instead of the entity.
    pub sub_selection: Option<usize>,
    /// Inbox of the message log, moved into `messages` every frame.
    pub status: String,
    pub messages: Vec<Message>,
    /// How many messages the log dropped to stay short.
    pub messages_gone: usize,
    pub show_messages: bool,
    pub settings: Settings,
    pub show_settings: bool,
    pub settings_view: SettingsView,
    /// The right button is turning the camera.
    pub looking: bool,
    /// Entities copied with their descendants.
    pub clipboard: Vec<EntityDef>,
    /// Deletion waiting for the user to confirm it.
    pub confirm: Option<Doomed>,
    pub rename: Option<Rename>,
    /// Viewport tab in logical window coordinates.
    pub viewport: Option<Rect>,
    /// Physical pixels in one unit of it, the zoom of the interface included.
    pub viewport_scale: f32,
    pub viewport_hovered: bool,
    /// Set by the ui to make the camera frame the selection.
    pub focus_requested: bool,
    /// False while a text field has the keyboard.
    pub keyboard_free: bool,
    /// Where the viewport camera is.
    pub camera_position: Vec3,
    /// Frames per second and milliseconds per frame, averaged over half a second.
    pub frame_rate: (f32, f32),
    /// Setting that was just changed with the mouse wheel.
    pub hud: Option<Hud>,
    /// Undo steps of edits outside the open map or prefab.
    pub project_history: ProjectHistory,
    /// Edits that become one step, with the document they belong to.
    group: Option<((Option<usize>, usize), Vec<Edit>)>,
    /// Documents that got a step from a group since `begin_group`, a group
    /// that went into another document makes a step there.
    grouped: Vec<(Option<usize>, usize)>,
    /// Steps of the project history before `begin_group`, a failed group
    /// takes back what came after.
    project_mark: usize,
    /// The first stamp of the open group, steps of documents with steps of their own count from it.
    own_mark: u64,
    /// Material shown in the inspector instead of the selected entity.
    pub selected_material: Option<usize>,
    /// Name of the sound cue the inspector shows.
    pub selected_cue: Option<String>,
    pub sound: crate::sound::Sounds,
    /// Set by the ui to open the file or folder picker of the import.
    pub import_requested: Option<ImportPick>,
    pub browser: crate::browse::Browser,
    /// Pictures of image files, loaded as the panels ask for them.
    pub thumbnails: crate::thumbnails::Thumbnails,
    /// Image that was dropped onto the viewport, to become a decal.
    pub decal_drop: Option<String>,
    /// Decal the inspector wants moved onto the surface below it.
    pub decal_settle: Option<EntityId>,
    /// Import waiting for the user to confirm it.
    pub import_plan: Option<Plan>,
    /// The picked files of an import a thread is looking at.
    pub import_reading: Option<crate::jobs::Job<Plan>>,
    /// Models of an import that a thread is still converting.
    pub conversion: Option<crate::import::Conversion>,
    pub export_requested: bool,
    pub show_game_settings: bool,
    /// Window with the lines of the last command of the game.
    pub show_output: bool,
    pub show_profiler: bool,
    /// The undo panel, every step of the open map and the project.
    pub show_history: bool,
    /// Runs the build command of the game.
    pub build_requested: bool,
    /// Window that builds the game to give it away.
    pub show_build: bool,
    /// Builds the game and asks it for its components.
    pub refresh_requested: bool,
    /// Takes the light of the reflection probes and light volumes in anew.
    pub rebake_requested: bool,
    /// Fits this light volume to the room around it.
    pub fit_volume: Option<EntityId>,
    /// What the last fit said, or why it could not fit.
    pub fit_outcome: Option<Result<String, String>>,
    /// Probes and volumes whose light is being taken in, as last seen.
    pub light_baking: usize,
    /// Builds the game and starts it on the map that is open.
    pub play_requested: bool,
    /// Ends the game the editor started, or its build.
    pub stop_requested: bool,
    /// The game the editor started is building or running.
    pub playing: bool,
    /// Export a thread is still writing.
    pub export: Option<crate::export::Running>,
    /// Way out of the project the user asked for.
    pub leave: Option<Leave>,
    /// The user decided to drop unsaved changes.
    pub leave_confirmed: bool,
    /// Unsaved documents an editor that ended without saving left behind.
    pub recovered: Vec<crate::recovery::Found>,
    /// How many of the documents changed outside were put off, the dialog asks again
    /// when there are more.
    pub outside_later: usize,
    /// The save that is running was started by the timer.
    pub autosaved: bool,
    /// The save that is running only reports when it fails.
    pub quiet_save: bool,
    /// Folder dialog for another project the user asked for.
    pub project_requested: Option<crate::recent::Pick>,
    /// Respawn the map once the edited material is loaded again.
    pub rebuild_after_reload: bool,
}

/// What happens after the project is left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    Quit,
    Open(std::path::PathBuf),
}

/// Entry of the message log.
#[derive(Debug, Clone)]
pub struct Message {
    pub text: String,
    pub error: bool,
}

/// What the import picker lets the user choose.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImportPick {
    Files,
    Folder,
}

/// What an inline name field edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameTarget {
    Entity(EntityId),
    Map(usize),
    Material(usize),
    Prefab(usize),
    Interface(usize),
    Cue(usize),
    Effect(usize),
    Sheet(usize),
    Table(usize),
    Text(usize),
    File(String),
    Layer(usize),
    Scatter(usize),
}

/// Name that is being typed in place of a list entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
    pub target: RenameTarget,
    pub text: String,
    /// The field was not drawn yet and still has to take the focus.
    pub fresh: bool,
}

/// A document that keeps steps of undo of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Own {
    Table(usize),
    Interface(usize),
    Cue(usize),
    Effect(usize),
    Sheet(usize),
    Text(usize),
}

/// Something that is deleted, its files go into the trash of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doomed {
    Material(usize),
    Prefab(usize),
    Table(usize),
    Interface(usize),
    Cue(usize),
    Effect(usize),
    Sheet(usize),
    Text(usize),
    File(String),
    /// Several things at once, named by their path in the project.
    Paths(Vec<String>),
}

impl Editor {
    /// Moves a pending status text into the message log.
    pub fn collect_status(&mut self) {
        if self.status.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.status);
        let lower = text.to_lowercase();
        let error = ["could not", "failed", "error", "is not "]
            .iter()
            .any(|mark| lower.contains(mark));
        self.messages.push(Message { text, error });
        // keeps the log bounded
        if self.messages.len() > 200 {
            self.messages.remove(0);
            self.messages_gone += 1;
        }
    }

    /// Text describing what `doomed` is, for the confirm dialog.
    pub fn doomed_name(&self, doomed: &Doomed) -> Option<String> {
        match doomed {
            Doomed::Material(index) => self.project.materials.get(*index).map(|m| m.name.clone()),
            Doomed::Prefab(index) => self.project.prefabs.get(*index).map(|p| p.name.clone()),
            Doomed::Table(index) => self.project.tables.get(*index).map(|t| t.name.clone()),
            Doomed::Interface(index) => {
                (self.project.interfaces.get(*index)).map(|doc| doc.name.clone())
            }
            Doomed::Cue(index) => self.project.cues.get(*index).map(|doc| doc.name.clone()),
            Doomed::Effect(index) => self.project.effects.get(*index).map(|doc| doc.name.clone()),
            Doomed::Sheet(index) => self.project.sheets.get(*index).map(|doc| doc.name.clone()),
            Doomed::Text(index) => self.project.texts.get(*index).map(|doc| doc.name.clone()),
            Doomed::File(file) => Some(file.clone()),
            Doomed::Paths(paths) => Some(format!("{} items", paths.len())),
        }
    }

    /// Deletes what was confirmed, its files go into the trash as a step of undo.
    pub fn delete_doomed(&mut self, doomed: Doomed) {
        let Some(name) = self.doomed_name(&doomed) else {
            return;
        };
        let paths = self.doomed_paths(&doomed);
        let slot = self.project.trash_slot();
        let before = self.project.begin_trash(slot);
        let result = self.delete_now(&doomed);
        if let Some(taken) = self.project.end_trash(before) {
            self.record_project(ProjectEdit::Deleted {
                label: format!("Delete {name}"),
                again: Again::Paths(paths),
                taken: Box::new(taken),
            });
        }
        self.sync = Sync::Rebuild;
        self.status = match result {
            Ok(()) => format!("deleted {name}"),
            Err(error) => format!("could not delete {name}: {error}"),
        };
    }

    /// The paths of what `doomed` names.
    fn doomed_paths(&self, doomed: &Doomed) -> Vec<String> {
        let project = &self.project;
        let path = match doomed {
            Doomed::Material(index) => project.materials.get(*index).map(|doc| &doc.path),
            Doomed::Prefab(index) => project.prefabs.get(*index).map(|doc| &doc.path),
            Doomed::Table(index) => project.tables.get(*index).map(|doc| &doc.path),
            Doomed::Interface(index) => project.interfaces.get(*index).map(|doc| &doc.path),
            Doomed::Cue(index) => project.cues.get(*index).map(|doc| &doc.path),
            Doomed::Effect(index) => project.effects.get(*index).map(|doc| &doc.path),
            Doomed::Sheet(index) => project.sheets.get(*index).map(|doc| &doc.path),
            Doomed::Text(index) => project.texts.get(*index).map(|doc| &doc.path),
            Doomed::File(file) => return vec![file.clone()],
            Doomed::Paths(paths) => return paths.clone(),
        };
        path.map(|path| vec![path.as_str().to_owned()])
            .unwrap_or_default()
    }

    /// Removes what `doomed` names, without a step of undo.
    fn delete_now(&mut self, doomed: &Doomed) -> crate::project::Result<()> {
        match doomed {
            Doomed::Paths(paths) => {
                let mut failed = Vec::new();
                for path in paths {
                    // an index only holds until the next one is removed
                    let Some(one) = self.doomed_at(path) else {
                        continue;
                    };
                    if let Err(error) = self.remove(&one) {
                        failed.push(format!("{path} ({error})"));
                    }
                }
                if failed.is_empty() {
                    Ok(())
                } else {
                    Err(failed.join(", ").into())
                }
            }
            one => self.remove(one),
        }
    }

    /// What lives at `path`: a material, a prefab or a plain file.
    pub fn doomed_at(&self, path: &str) -> Option<Doomed> {
        let project = &self.project;
        if let Some(index) = project
            .materials
            .iter()
            .position(|m| m.path.as_str() == path)
        {
            return Some(Doomed::Material(index));
        }
        if let Some(index) = project.prefabs.iter().position(|p| p.path.as_str() == path) {
            return Some(Doomed::Prefab(index));
        }
        if let Some(index) = (project.interfaces.iter()).position(|doc| doc.path.as_str() == path) {
            return Some(Doomed::Interface(index));
        }
        if let Some(index) = (project.cues.iter()).position(|doc| doc.path.as_str() == path) {
            return Some(Doomed::Cue(index));
        }
        if let Some(index) = (project.effects.iter()).position(|doc| doc.path.as_str() == path) {
            return Some(Doomed::Effect(index));
        }
        if let Some(index) = (project.sheets.iter()).position(|doc| doc.path.as_str() == path) {
            return Some(Doomed::Sheet(index));
        }
        if let Some(index) = (project.tables.iter()).position(|doc| doc.path.as_str() == path) {
            return Some(Doomed::Table(index));
        }
        if let Some(index) = (project.texts.iter()).position(|doc| doc.path.as_str() == path) {
            return Some(Doomed::Text(index));
        }
        project
            .assets
            .iter()
            .any(|file| file == path)
            .then(|| Doomed::File(path.to_owned()))
    }

    fn remove(&mut self, doomed: &Doomed) -> crate::project::Result<()> {
        match doomed {
            Doomed::Material(index) => {
                let result = self.project.remove_material(*index);
                // indices behind the removed one moved up
                self.selected_material = match self.selected_material {
                    Some(selected) if selected == *index => None,
                    Some(selected) if selected > *index => Some(selected - 1),
                    other => other,
                };
                result
            }
            Doomed::Prefab(index) if self.active_prefab == Some(*index) => {
                Err("it is being edited, go back to the map first".into())
            }
            Doomed::Prefab(index) => {
                let before = self.project.prefabs.len();
                let result = self.project.remove_prefab(*index);
                // a file that could not be removed still took the prefab out
                if self.project.prefabs.len() < before
                    && let Some(active) = &mut self.active_prefab
                    && *active > *index
                {
                    *active -= 1;
                }
                result
            }
            Doomed::Table(index) => {
                let name = self.project.tables.get(*index).map(|doc| doc.name.clone());
                let open = name.is_some() && self.data.table == name;
                let result = self.project.remove_table(*index);
                if result.is_ok() && open {
                    self.data = Default::default();
                }
                result
            }
            Doomed::Interface(index) => {
                let name = (self.project.interfaces.get(*index)).map(|doc| doc.name.clone());
                let open = name.is_some() && self.ui_edit.doc == name;
                let result = self.project.remove_interface(*index);
                if result.is_ok() && open {
                    self.ui_edit.close();
                }
                result
            }
            Doomed::Cue(index) => {
                let name = (self.project.cues.get(*index)).map(|doc| doc.name.clone());
                let result = self.project.remove_cue(*index);
                if result.is_ok() && name.is_some() && self.selected_cue == name {
                    self.selected_cue = None;
                }
                result
            }
            Doomed::Text(index) => {
                let name = self.project.texts.get(*index).map(|doc| doc.name.clone());
                let open = name.is_some() && self.data.text == name;
                let result = self.project.remove_text(*index);
                if result.is_ok() && open {
                    self.data = Default::default();
                }
                result
            }
            Doomed::Sheet(index) => {
                let name = (self.project.sheets.get(*index)).map(|doc| doc.name.clone());
                let open = name.is_some() && self.sheet.doc == name;
                let result = self.project.remove_sheet(*index);
                if result.is_ok() && open {
                    self.sheet.close();
                }
                result
            }
            Doomed::Effect(index) => {
                let name = (self.project.effects.get(*index)).map(|doc| doc.name.clone());
                let open = name.is_some() && self.vfx.doc == name;
                let result = self.project.remove_effect(*index);
                if result.is_ok() && open {
                    self.vfx.close();
                }
                result
            }
            Doomed::File(file) => {
                let result = self.project.remove_asset(file);
                let open = self.clip_doc().is_some_and(|doc| doc.path.as_str() == file);
                if result.is_ok() && open {
                    self.close_clip();
                }
                result
            }
            Doomed::Paths(_) => Ok(()),
        }
    }

    /// Adds a copy of a material and selects it.
    pub fn duplicate_material(&mut self, index: usize) {
        let def = self.project.materials[index].def.clone();
        match self.project.add_material(def) {
            Ok(copy) => self.selected_material = Some(copy),
            Err(error) => self.status = format!("could not create material: {error}"),
        }
    }

    /// Remembers an entity with its descendants for `paste`.
    pub fn copy(&mut self, id: EntityId) {
        self.copy_all(&[id]);
    }

    /// Copies entities with everything below them.
    pub fn copy_all(&mut self, ids: &[EntityId]) {
        let tops = self.tops(ids);
        let all = self.subtrees(&tops);
        self.clipboard = self
            .map()
            .def
            .entities
            .iter()
            .filter(|entity| all.contains(&entity.id))
            .cloned()
            .map(|mut copy| {
                if tops.contains(&copy.id) {
                    copy.parent = None;
                }
                copy
            })
            .collect();
    }

    /// Adds the copied entities to the open map or prefab and selects their root.
    pub fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let first = next_entity_id(&self.map().def.entities).0;
        let ids: HashMap<EntityId, EntityId> = self
            .clipboard
            .iter()
            .zip(first..)
            .map(|(entity, next)| (entity.id, EntityId(next)))
            .collect();
        let mut copies = self.clipboard.clone();
        let mut root = None;
        let mut given = HashSet::new();
        for copy in &mut copies {
            copy.id = ids[&copy.id];
            match copy.parent {
                Some(parent) => copy.parent = ids.get(&parent).copied(),
                None => {
                    copy.name = self.unique_name_besides(&copy.name, &given);
                    given.insert(copy.name.clone());
                    root = Some(copy.id);
                }
            }
            point_at_copies(copy, &ids);
        }
        self.apply(Edit::Add(copies), false);
        self.selected_material = None;
        self.selected_cue = None;
        self.selection = root;
    }

    pub fn new(project: Project) -> Self {
        Self {
            project,
            active_map: 0,
            active_prefab: None,
            shown_maps: BTreeSet::new(),
            show_cells: false,
            nav: Default::default(),
            show_colliders: true,
            show_effects: true,
            animate_paths: true,
            path_edit: None,
            show_lod: false,
            preview_dof: false,
            sky_effects: true,
            tile_brush: None,
            tile_tool: TileTool::Pen,
            tile_drag: None,
            palette: None,
            selection: None,
            picked: BTreeSet::new(),
            box_select: None,
            outline: Outline::default(),
            sync: Sync::Rebuild,
            patched: Vec::new(),
            respawned: Vec::new(),
            tile_cells: Vec::new(),
            terrain_changed: false,
            sky_changed: false,
            sea_changed: false,
            sky_hour: 12.0,
            sky_day: 0,
            sky_playing: false,
            status: String::new(),
            messages: Vec::new(),
            show_messages: false,
            settings: Settings::default(),
            show_settings: false,
            settings_view: SettingsView::default(),
            looking: false,
            clipboard: Vec::new(),
            confirm: None,
            rename: None,
            viewport: None,
            viewport_scale: 1.0,
            viewport_hovered: false,
            focus_requested: false,
            keyboard_free: true,
            camera_position: Vec3::ZERO,
            frame_rate: (0.0, 0.0),
            hud: None,
            project_history: ProjectHistory::default(),
            selected_material: None,
            selected_cue: None,
            sound: Default::default(),
            import_requested: None,
            browser: Default::default(),
            thumbnails: Default::default(),
            decal_drop: None,
            decal_settle: None,
            import_plan: None,
            import_reading: None,
            conversion: None,
            export_requested: false,
            group: None,
            grouped: Vec::new(),
            project_mark: 0,
            own_mark: 0,
            messages_gone: 0,
            show_game_settings: false,
            show_output: false,
            show_profiler: false,
            show_history: false,
            build_requested: false,
            show_build: false,
            refresh_requested: false,
            rebake_requested: false,
            fit_volume: None,
            fit_outcome: None,
            light_baking: 0,
            play_requested: false,
            stop_requested: false,
            playing: false,
            export: None,
            leave: None,
            leave_confirmed: false,
            recovered: Vec::new(),
            outside_later: 0,
            autosaved: false,
            quiet_save: false,
            project_requested: None,
            rebuild_after_reload: false,
            workspace: Workspace::default(),
            terraform: Terraform::default(),
            generating: None,
            heightmap: None,
            collider: ColliderState::default(),
            anim: AnimState::default(),
            data: Default::default(),
            behavior: Default::default(),
            material_graph: Default::default(),
            ui_edit: Default::default(),
            vfx: Default::default(),
            sheet: Default::default(),
            ui_stage: Default::default(),
            lod: LodState::default(),
            sub_selection: None,
        }
    }

    /// The document that is edited, a map or a prefab.
    pub fn map(&self) -> &MapDoc {
        match self.active_prefab {
            Some(index) => &self.project.prefabs[index],
            None => &self.project.maps[self.active_map],
        }
    }

    /// Whether the edited document is shown with the 2d or the 3d camera.
    pub fn view_kind(&self) -> MapKind {
        // a stage always shows a model
        if self.staging() {
            return MapKind::D3;
        }
        if self.active_prefab.is_none() {
            return self.map().def.kind;
        }
        // prefabs have no kind, flat content decides
        let flat = self.map().def.entities.iter().any(|entity| {
            entity.components.iter().any(|component| {
                matches!(
                    component,
                    ComponentDef::Sprite(_) | ComponentDef::TilemapLayer(_)
                )
            })
        });
        if flat { MapKind::D2 } else { MapKind::D3 }
    }

    /// The edited document for a change, its caches are dropped.
    fn map_mut(&mut self) -> &mut MapDoc {
        let map = self.doc_mut();
        map.touch();
        map
    }

    fn doc_mut(&mut self) -> &mut MapDoc {
        match self.active_prefab {
            Some(index) => &mut self.project.prefabs[index],
            None => &mut self.project.maps[self.active_map],
        }
    }

    pub fn entity(&self, id: EntityId) -> Option<&EntityDef> {
        self.map().entity(id)
    }

    /// Tile layer of the selected entity.
    pub fn selected_layer(&self) -> Option<&TilemapLayerDef> {
        self.layer_of(self.selection?)
    }

    /// Tile layer of an entity.
    pub fn layer_of(&self, id: EntityId) -> Option<&TilemapLayerDef> {
        let entity = self.entity(id)?;
        entity
            .components
            .iter()
            .find_map(|component| match component {
                ComponentDef::TilemapLayer(layer) => Some(layer),
                _ => None,
            })
    }

    /// Whether clicks in the viewport place tiles instead of selecting.
    pub fn painting(&self) -> bool {
        self.tile_brush.is_some() && self.selected_layer().is_some()
    }

    /// Puts `ink` on the cells of the selected layer. A stroke of the pen
    /// joins the step of undo before it, a rectangle or fill is its own.
    pub fn ink_tiles(&mut self, cells: &[IVec2], ink: TileInk, stroke: bool) {
        let Some(entity) = self.selection else {
            return;
        };
        let Some(cells) = self
            .selected_layer()
            .filter(|layer| layer.chunk_size > 0)
            .map(|layer| layer.ink(cells, ink))
        else {
            return;
        };
        if !cells.is_empty() {
            self.apply(Edit::Tiles { entity, cells }, stroke);
        }
    }

    /// Selects an entity, which also takes the inspector back from a material.
    pub fn select(&mut self, id: Option<EntityId>) {
        self.picked.clear();
        if self.selection != id {
            self.sub_selection = None;
        }
        self.selection = id;
        self.selected_material = None;
        self.selected_cue = None;
    }

    /// Opens a map shown beside with one of its entities selected, the map
    /// that was open stays beside it.
    pub fn open_beside(&mut self, index: usize, id: EntityId) {
        if !self.fits_beside(index) || self.active_prefab.is_some() {
            return;
        }
        let was = self.active_map;
        self.shown_maps.remove(&index);
        self.switch_map(index);
        self.shown_maps.insert(was);
        self.select(Some(id));
    }

    /// Ends the question of a document changed outside: `take` reads the file.
    /// Follows a document that left `outside`.
    pub fn settle_outside_done(&mut self, take: bool) {
        self.outside_later = self.outside_later.min(self.project.outside.len());
        if take {
            self.sync = Sync::Rebuild;
        }
    }

    pub fn settle_outside(&mut self, path: &str, take: bool) {
        match self.project.settle_outside(path, take) {
            Ok(()) => {
                self.settle_outside_done(take);
                self.status = match take {
                    true => format!("read {path} again"),
                    false => format!("{path} is written over on the next save"),
                };
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    /// Shows the documents a recovery took back, in the open editors and the status bar.
    pub fn after_recover(&mut self, failed: &[String]) {
        self.sync = Sync::Rebuild;
        self.status = match failed {
            [] => "recovered the unsaved documents, save to keep them".to_owned(),
            _ => format!("could not recover {}", failed.join(", ")),
        };
    }

    pub fn switch_map(&mut self, index: usize) {
        let changes = index != self.active_map || self.active_prefab.is_some();
        if changes && index < self.project.maps.len() {
            self.leave_prefab();
            self.active_map = index;
            self.selection = None;
            self.forget_hidden();
            self.sync = Sync::Rebuild;
        }
    }

    pub fn rename_map(&mut self, name: &str) {
        if let Err(error) = self.project.rename_map(self.active_map, name) {
            self.status = format!("could not rename the map: {error}");
        }
    }

    /// Current name of something that can be renamed.
    fn name_of(&self, target: &RenameTarget) -> Option<String> {
        let project = &self.project;
        match target {
            RenameTarget::Entity(id) => self.entity(*id).map(|entity| entity.name.clone()),
            RenameTarget::Map(index) => project.maps.get(*index).map(|map| map.name.clone()),
            RenameTarget::Material(index) => project.materials.get(*index).map(|m| m.name.clone()),
            RenameTarget::Prefab(index) => project.prefabs.get(*index).map(|p| p.name.clone()),
            RenameTarget::Interface(index) => {
                (project.interfaces.get(*index)).map(|doc| doc.name.clone())
            }
            RenameTarget::Cue(index) => project.cues.get(*index).map(|doc| doc.name.clone()),
            RenameTarget::Effect(index) => project.effects.get(*index).map(|doc| doc.name.clone()),
            RenameTarget::Sheet(index) => project.sheets.get(*index).map(|doc| doc.name.clone()),
            RenameTarget::Table(index) => project.tables.get(*index).map(|doc| doc.name.clone()),
            RenameTarget::Text(index) => project.texts.get(*index).map(|doc| doc.name.clone()),
            RenameTarget::File(file) => {
                let base = file
                    .rsplit_once('/')
                    .map_or(file.as_str(), |(_, base)| base);
                let stem = crate::project::split_file_name(base).0;
                project.assets.contains(file).then(|| stem.to_owned())
            }
            RenameTarget::Layer(index) => self
                .terrain()
                .and_then(|terrain| terrain.layers.get(*index))
                .map(|layer| layer.name.clone()),
            RenameTarget::Scatter(index) => self
                .terrain()
                .and_then(|terrain| terrain.scatter.get(*index))
                .map(|kind| kind.name.clone()),
        }
    }

    /// Opens the name field for `target`.
    pub fn start_rename(&mut self, target: RenameTarget) {
        self.rename = self.name_of(&target).map(|text| Rename {
            target,
            text,
            fresh: true,
        });
    }

    /// Closes the name field, `commit` applies what was typed.
    pub fn finish_rename(&mut self, commit: bool) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let name = rename.text.trim();
        if !commit || name.is_empty() || self.name_of(&rename.target).as_deref() == Some(name) {
            return;
        }
        let renamed = self.named(&rename.target);
        if let Some(to) = self.rename_now(rename.target, name)
            && let Some((kind, from)) = renamed
        {
            self.record_project(ProjectEdit::Renamed { kind, from, to });
        }
    }

    /// What `target` is called in a step of undo, by its kind and its name or path.
    fn named(&self, target: &RenameTarget) -> Option<(Named, String)> {
        let kind = match target {
            RenameTarget::Map(_) => Named::Map,
            RenameTarget::Material(_) => Named::Material,
            RenameTarget::Prefab(_) => Named::Prefab,
            RenameTarget::Interface(_) => Named::Interface,
            RenameTarget::Cue(_) => Named::Cue,
            RenameTarget::Effect(_) => Named::Effect,
            RenameTarget::Sheet(_) => Named::Sheet,
            RenameTarget::Table(_) => Named::Table,
            RenameTarget::Text(_) => Named::Text,
            RenameTarget::File(file) => return Some((Named::File, file.clone())),
            // steps of the map itself
            RenameTarget::Entity(_) | RenameTarget::Layer(_) | RenameTarget::Scatter(_) => {
                return None;
            }
        };
        Some((kind, self.name_of(target)?))
    }

    /// What has the name or path `name` of kind `kind` right now.
    fn target_named(&self, kind: Named, name: &str) -> Option<RenameTarget> {
        let project = &self.project;
        fn at<'a>(mut names: impl Iterator<Item = &'a String>, name: &str) -> Option<usize> {
            names.position(|known| known == name)
        }
        Some(match kind {
            Named::Map => RenameTarget::Map(at(project.maps.iter().map(|d| &d.name), name)?),
            Named::Material => {
                RenameTarget::Material(at(project.materials.iter().map(|d| &d.name), name)?)
            }
            Named::Prefab => {
                RenameTarget::Prefab(at(project.prefabs.iter().map(|d| &d.name), name)?)
            }
            Named::Interface => {
                RenameTarget::Interface(at(project.interfaces.iter().map(|d| &d.name), name)?)
            }
            Named::Cue => RenameTarget::Cue(at(project.cues.iter().map(|d| &d.name), name)?),
            Named::Effect => {
                RenameTarget::Effect(at(project.effects.iter().map(|d| &d.name), name)?)
            }
            Named::Sheet => RenameTarget::Sheet(at(project.sheets.iter().map(|d| &d.name), name)?),
            Named::Table => RenameTarget::Table(at(project.tables.iter().map(|d| &d.name), name)?),
            Named::Text => RenameTarget::Text(at(project.texts.iter().map(|d| &d.name), name)?),
            Named::File => {
                let file = project.assets.iter().find(|file| *file == name)?;
                RenameTarget::File(file.clone())
            }
        })
    }

    /// Gives a step of renaming one direction: what is called `from` is called after `to` again.
    fn rename_back(&mut self, kind: Named, from: &str, to: &str) {
        let Some(target) = self.target_named(kind, from) else {
            self.status = format!("{from} is no longer there to rename");
            return;
        };
        let name = match kind {
            // a file is renamed by its name without folder and ending
            Named::File => {
                let base = to.rsplit_once('/').map_or(to, |(_, base)| base);
                crate::project::split_file_name(base).0.to_owned()
            }
            _ => to.to_owned(),
        };
        self.rename_now(target, &name);
    }

    /// Renames without a step of undo. Answers the new name, or path for a file.
    fn rename_now(&mut self, target: RenameTarget, name: &str) -> Option<String> {
        match target {
            RenameTarget::Entity(id) => {
                if let Some(mut entity) = self.entity(id).cloned() {
                    entity.name = name.to_owned();
                    self.set_entity(entity, false);
                }
                None
            }
            RenameTarget::Layer(index) => {
                if let Some(mut terrain) = self.terrain().cloned() {
                    terrain.layers[index].name = name.to_owned();
                    self.set_terrain(terrain, false);
                }
                None
            }
            RenameTarget::Scatter(index) => {
                if let Some(mut terrain) = self.terrain().cloned() {
                    terrain.scatter[index].name = name.to_owned();
                    self.set_terrain(terrain, false);
                }
                None
            }
            RenameTarget::Map(index) => {
                let old = self.project.maps[index].name.clone();
                match self.project.rename_map(index, name) {
                    Ok(()) => {
                        self.project_history.rename_map(&old, name);
                        self.status = format!("renamed {old} to {name}");
                        Some(name.to_owned())
                    }
                    Err(error) => {
                        self.status = format!("could not rename {old}: {error}");
                        None
                    }
                }
            }
            RenameTarget::Material(index) => {
                let old = self.project.materials[index].path.clone();
                let result = self.project.rename_material(index, name);
                let new = self.project.materials[index].path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::Prefab(index) => {
                let old = self.project.prefabs[index].path.clone();
                let result = self.project.rename_prefab(index, name);
                let new = self.project.prefabs[index].path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::Interface(index) => {
                let old = self.project.interfaces[index].path.clone();
                let before = self.project.interfaces[index].name.clone();
                let result = self.project.rename_interface(index, name);
                let doc = &self.project.interfaces[index];
                if self.ui_edit.doc.as_deref() == Some(before.as_str()) {
                    self.ui_edit.doc = Some(doc.name.clone());
                }
                let new = doc.path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::Cue(index) => {
                let old = self.project.cues[index].path.clone();
                let before = self.project.cues[index].name.clone();
                let result = self.project.rename_cue(index, name);
                let doc = &self.project.cues[index];
                if self.selected_cue.as_deref() == Some(before.as_str()) {
                    self.selected_cue = Some(doc.name.clone());
                }
                let new = doc.path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::Sheet(index) => {
                let old = self.project.sheets[index].path.clone();
                let before = self.project.sheets[index].name.clone();
                let result = self.project.rename_sheet(index, name);
                let doc = &self.project.sheets[index];
                if self.sheet.doc.as_deref() == Some(before.as_str()) {
                    self.sheet.doc = Some(doc.name.clone());
                }
                let new = doc.path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::Effect(index) => {
                let old = self.project.effects[index].path.clone();
                let before = self.project.effects[index].name.clone();
                let result = self.project.rename_effect(index, name);
                let doc = &self.project.effects[index];
                if self.vfx.doc.as_deref() == Some(before.as_str()) {
                    self.vfx.doc = Some(doc.name.clone());
                }
                let new = doc.path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::Table(index) => {
                let old = self.project.tables[index].path.clone();
                let before = self.project.tables[index].name.clone();
                let result = self.project.rename_table(index, name);
                if result.is_ok() && self.data.table.as_deref() == Some(before.as_str()) {
                    self.data.table = Some(name.to_owned());
                }
                let new = self.project.tables[index].path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::Text(index) => {
                let old = self.project.texts[index].path.clone();
                let before = self.project.texts[index].name.clone();
                let result = self.project.rename_text(index, name);
                if result.is_ok() && self.data.text.as_deref() == Some(before.as_str()) {
                    self.data.text = Some(name.to_owned());
                }
                let new = self.project.texts[index].path.clone();
                self.renamed_file(&old, &new, result)
                    .then(|| name.to_owned())
            }
            RenameTarget::File(file) => {
                let old = AssetRef::new(file.as_str());
                match self.project.rename_asset(&file, name) {
                    Ok(new) => {
                        let new = AssetRef::new(new);
                        self.renamed_file(&old, &new, Ok(())).then(|| new.0.clone())
                    }
                    Err(error) => {
                        self.renamed_file(&old, &old, Err(error));
                        None
                    }
                }
            }
        }
    }

    /// Follows a moved file in the views and the undo steps.
    fn renamed_file(
        &mut self,
        old: &AssetRef,
        new: &AssetRef,
        result: crate::project::Result<()>,
    ) -> bool {
        match result {
            Ok(()) => {
                self.project_history.redirect(old, new);
                self.sync = Sync::Rebuild;
                self.status = format!("renamed {} to {}", old.as_str(), new.as_str());
                true
            }
            Err(error) => {
                self.status = format!("could not rename {}: {error}", old.as_str());
                false
            }
        }
    }

    /// Whether a map can be shown next to the open one: another map of its kind.
    pub fn fits_beside(&self, index: usize) -> bool {
        let kind = self.project.maps[self.active_map].def.kind;
        index != self.active_map
            && (self.project.maps.get(index)).is_some_and(|map| map.def.kind == kind)
    }

    /// The maps that are shown next to the open one right now.
    pub fn maps_beside(&self) -> Vec<usize> {
        if self.active_prefab.is_some() {
            return Vec::new();
        }
        let shown = self.shown_maps.iter().copied();
        shown.filter(|index| self.fits_beside(*index)).collect()
    }

    /// Deletes the open map and shows the one before it.
    pub fn delete_map(&mut self) {
        let name = self.project.maps[self.active_map].name.clone();
        let slot = self.project.trash_slot();
        let before = self.project.begin_trash(slot);
        let result = self.remove_map_at(self.active_map);
        if let Some(taken) = self.project.end_trash(before) {
            self.record_project(ProjectEdit::Deleted {
                label: format!("Delete map {name}"),
                again: Again::Map(name.clone()),
                taken: Box::new(taken),
            });
        }
        self.status = match result {
            Ok(()) => format!("deleted map {name}"),
            Err(error) => format!("could not delete the map: {error}"),
        };
    }

    fn remove_map_at(&mut self, index: usize) -> crate::project::Result<()> {
        let open = self.project.maps[self.active_map].name.clone();
        let before = self.project.maps.len();
        let result = self.project.remove_map(index);
        // a file that could not be removed still took the map out
        if self.project.maps.len() < before {
            self.active_map = (self.project.maps.iter())
                .position(|map| map.name == open)
                .unwrap_or(index.saturating_sub(1));
            // the places of the maps behind it moved
            self.shown_maps.clear();
            self.selection = None;
            self.sync = Sync::Rebuild;
        }
        result
    }

    /// Edits a prefab instead of the map.
    pub fn open_prefab(&mut self, index: usize) {
        if self.active_prefab != Some(index) && index < self.project.prefabs.len() {
            self.leave_prefab();
            self.active_prefab = Some(index);
            self.selection = None;
            self.forget_hidden();
            self.selected_material = None;
            self.selected_cue = None;
            self.sync = Sync::Rebuild;
        }
    }

    /// Writes the edited prefab so the maps using it show the changes.
    fn leave_prefab(&mut self) {
        if let Some(index) = self.active_prefab.take() {
            if let Err(error) = self.project.write_prefab(index) {
                self.status = format!("could not write prefab: {error}");
            }
            self.project.sync_variants();
        }
    }

    /// Adds an instance of a prefab and selects it.
    pub fn place_prefab(&mut self, index: usize) {
        if let Some(open) = self.active_prefab {
            let outer = &self.project.prefabs[open].path;
            if self
                .project
                .prefab_reaches(&self.project.prefabs[index].path, outer)
            {
                self.status = "a prefab cannot hold itself, not even inside another".to_owned();
                return;
            }
        }
        let prefab = &self.project.prefabs[index];
        let name = prefab.name.clone();
        let instance = ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: prefab.path.clone(),
            overrides: Vec::new(),
        });
        self.add_entity(&name, None, vec![instance]);
    }

    /// Writes what the instance on `id` changes into its prefab, for every
    /// instance of it, and takes the changes off this one. Answers the name
    /// of the prefab and how many of its entities are different now. It is a
    /// step of undo in the prefab and one in the document of the instance.
    pub fn apply_instance(&mut self, id: EntityId) -> Result<(String, usize), String> {
        let Some(mut entity) = self.entity(id).cloned() else {
            return Err(format!("there is no entity {}", id.0));
        };
        let instances = || {
            entity
                .components
                .iter()
                .filter_map(|component| match component {
                    ComponentDef::PrefabInstance(instance) => Some(instance),
                    _ => None,
                })
        };
        let changed = instances().find(|instance| !instance.overrides.is_empty());
        let Some(instance) = changed.or_else(|| instances().next()).cloned() else {
            return Err(format!("{:?} is no instance of a prefab", entity.name));
        };
        let prefabs = &self.project.prefabs;
        let Some(index) = prefabs
            .iter()
            .position(|prefab| prefab.path == instance.prefab)
        else {
            return Err(format!(
                "the project has no prefab {}",
                instance.prefab.as_str()
            ));
        };
        if self.active_prefab == Some(index) {
            return Err("a prefab cannot be written into itself".to_owned());
        }
        let name = prefabs[index].name.clone();
        let entities = &prefabs[index].def.entities;
        let patched = with_overrides(entities, &instance).into_owned();
        let by_id: HashMap<EntityId, &EntityDef> = entities.iter().map(|e| (e.id, e)).collect();
        let kept: HashSet<EntityId> = patched.iter().map(|e| e.id).collect();
        let changes: Vec<EntityDef> = (patched.iter())
            .filter(|after| by_id.get(&after.id).is_some_and(|before| *before != *after))
            .cloned()
            .collect();
        // left out entities go, added ones get ids of the prefab
        let gone: Vec<EntityId> = (entities.iter())
            .filter(|entity| !kept.contains(&entity.id))
            .map(|entity| entity.id)
            .collect();
        let first = prefabs[index].def.next_entity_id().0;
        let renumber: HashMap<EntityId, EntityId> = (patched.iter())
            .filter(|e| !by_id.contains_key(&e.id))
            .zip(first..)
            .map(|(entity, id)| (entity.id, EntityId(id)))
            .collect();
        let added: Vec<EntityDef> = (patched.iter())
            .filter(|e| !by_id.contains_key(&e.id))
            .map(|entity| {
                let mut entity = entity.clone();
                entity.id = renumber[&entity.id];
                entity.parent = entity
                    .parent
                    .map(|p| renumber.get(&p).copied().unwrap_or(p));
                entity
            })
            .collect();
        let count = changes.len() + gone.len() + added.len();

        let origin = (self.active_prefab, self.active_map);
        let selection = self.selection;
        // inside of a group the change of the document splits it by itself
        let own = self.group.is_none();
        if count > 0 {
            self.open_prefab(index);
            if own {
                self.begin_group();
            }
            for after in &changes {
                self.set_entity(after.clone(), false);
            }
            if !gone.is_empty() {
                self.delete_all(&gone);
            }
            if !added.is_empty() {
                self.apply(Edit::Add(added), false);
            }
            if own {
                self.end_group();
            }
            // leaving the prefab writes it, the maps show it from the file
            match origin {
                (Some(prefab), _) => self.open_prefab(prefab),
                (None, map) => self.switch_map(map),
            }
            self.selection = selection;
        }
        for component in &mut entity.components {
            if let ComponentDef::PrefabInstance(own) = component
                && own.prefab == instance.prefab
            {
                own.overrides.clear();
            }
        }
        self.set_entity(entity, false);
        Ok((name, count))
    }

    /// Drops what the instance on `id` changes, on one entity of its prefab
    /// or on all of them. Answers how many changes went.
    pub fn revert_instance(
        &mut self,
        id: EntityId,
        target: Option<EntityId>,
    ) -> Result<usize, String> {
        let Some(mut entity) = self.entity(id).cloned() else {
            return Err(format!("there is no entity {}", id.0));
        };
        let mut instances = 0;
        let mut dropped = 0;
        for component in &mut entity.components {
            if let ComponentDef::PrefabInstance(instance) = component {
                instances += 1;
                let before = instance.overrides.len();
                (instance.overrides)
                    .retain(|patch| target.is_some_and(|only| patch.target != only));
                dropped += before - instance.overrides.len();
            }
        }
        if instances == 0 {
            return Err(format!("{:?} is no instance of a prefab", entity.name));
        }
        self.set_entity(entity, false);
        Ok(dropped)
    }

    /// Moves an entity with its descendants into a new prefab and leaves an
    /// instance of it in their place.
    pub fn make_prefab(&mut self, id: EntityId) {
        let Some(root) = self.entity(id).cloned() else {
            return;
        };
        let subtree = self.subtree(id);
        let removed: Vec<(usize, EntityDef)> = self
            .map()
            .def
            .entities
            .iter()
            .enumerate()
            .filter(|(_, e)| subtree.contains(&e.id))
            .map(|(index, e)| (index, e.clone()))
            .collect();
        let entities = removed
            .iter()
            .map(|(_, entity)| {
                let mut entity = entity.clone();
                // the instance carries the placement of the root
                if entity.id == id {
                    entity.parent = None;
                    entity.transform = Default::default();
                }
                entity
            })
            .collect();
        let index = match self.project.add_prefab(entities) {
            Ok(index) => index,
            Err(error) => {
                self.status = format!("could not create prefab: {error}");
                return;
            }
        };
        let mut instance = EntityDef::new(id, root.name);
        instance.parent = root.parent;
        instance.transform = root.transform;
        instance.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: self.project.prefabs[index].path.clone(),
            overrides: Vec::new(),
        })];
        let edit = Edit::Group(vec![Edit::Remove(removed), Edit::Add(vec![instance])]);
        self.apply(edit, false);
        self.status = format!("created {}", self.project.prefabs[index].name);
    }

    /// Brings the document and the preview in line with an edit that was made.
    fn request(&mut self, edit: &Edit) {
        let mut tiles = Vec::new();
        edit.tiles(&mut tiles);
        let map = self.map_mut();
        map.settle_terrain(&tiles);
        map.dirty = true;
        if edit.terrain_only() {
            // the terrain is patched, the entities of the map stay
            self.terrain_changed = true;
            return;
        }
        if edit.sky_only() {
            self.sky_changed = true;
            return;
        }
        if edit.sea_only() {
            self.sea_changed = true;
            return;
        }
        if edit.nav_only() {
            return;
        }
        if let Edit::Tiles { entity, cells } = edit {
            // the spawned layer gets the same cells, a stroke must not respawn the map
            let cells = cells.iter().map(|(cell, ..)| (*entity, *cell));
            self.tile_cells.extend(cells);
            self.sync = self.sync.max(Sync::Tiles);
            return;
        }
        let sync = if edit.transform_only() {
            Sync::Transforms
        } else if let Some(id) = edit.patchable()
            && self.sync != Sync::Tiles
        {
            if !self.patched.contains(&id) {
                self.patched.push(id);
            }
            Sync::Entities
        } else if let Some(ids) = edit.respawned() {
            self.respawned.extend(ids);
            Sync::Respawn
        } else {
            Sync::Rebuild
        };
        self.sync = self.sync.max(sync);
    }

    /// Applies an edit and records it for undo.
    pub fn apply(&mut self, edit: Edit, coalesce: bool) {
        let map = self.map_mut();
        edit.apply(&mut map.def, &mut map.field);
        self.record(edit, coalesce);
    }

    /// Records an edit the document already contains.
    fn record(&mut self, edit: Edit, coalesce: bool) {
        self.request(&edit);
        self.project_history.clear_redo();
        let open = (self.active_prefab, self.active_map);
        if self.group.as_ref().is_some_and(|group| group.0 != open) {
            // a group is one step of one document
            self.close_group();
            self.group = Some((open, Vec::new()));
        }
        match &mut self.group {
            Some((_, edits)) => edits.push(edit),
            None => self.map_mut().history.push(edit, coalesce),
        }
    }

    /// Everything recorded until `end_group` becomes one step of undo.
    pub fn begin_group(&mut self) {
        if self.group.is_none() {
            self.group = Some(((self.active_prefab, self.active_map), Vec::new()));
            self.grouped.clear();
            // a material edit of the group never grows a step from before it
            self.project_history.seal();
            self.project_mark = self.project_history.mark();
            self.own_mark = crate::history::next_stamp();
        }
    }

    /// Ends what `begin_group` started. Answers whether anything was recorded.
    pub fn end_group(&mut self) -> bool {
        let recorded = self.group.as_ref().is_some_and(|group| !group.1.is_empty());
        self.close_group();
        recorded
    }

    fn close_group(&mut self) {
        let Some(((prefab, map), mut edits)) = self.group.take() else {
            return;
        };
        let doc = match prefab {
            Some(index) => self.project.prefabs.get_mut(index),
            None => self.project.maps.get_mut(map),
        };
        let Some(doc) = doc else {
            return;
        };
        if !edits.is_empty() {
            self.grouped.push((prefab, map));
        }
        match edits.len() {
            0 => {}
            1 => doc.history.push(edits.remove(0), false),
            _ => doc.history.push(Edit::Group(edits), false),
        }
        doc.history.seal();
    }

    /// Takes back for good the steps the group since `begin_group` left, in
    /// every document it went into, whichever is open now.
    pub fn drop_group(&mut self) {
        self.close_group();
        let open = (self.active_prefab, self.active_map);
        for (prefab, map) in std::mem::take(&mut self.grouped).into_iter().rev() {
            // the open document is what `request` and `map_mut` look at
            (self.active_prefab, self.active_map) = (prefab, map);
            let doc = self.map_mut();
            let Some(edit) = doc.history.undo(&mut doc.def, &mut doc.field).cloned() else {
                continue;
            };
            doc.history.clear_redo();
            if (prefab, map) == open {
                self.request(&edit);
            }
        }
        (self.active_prefab, self.active_map) = open;
        // materials and the default map the group changed get their old state
        for edit in self.project_history.drop_after(self.project_mark) {
            self.put_project(&edit, false);
        }
        // tables, texts and the like the group changed
        let mark = self.own_mark;
        for own in self
            .own_docs()
            .into_iter()
            .map(|(own, ..)| own)
            .collect::<Vec<_>>()
        {
            self.own_drop(own, mark);
        }
        self.drop_stale_selection();
    }

    /// The next edit is a step of its own, it never grows the one before.
    pub fn seal_history(&mut self) {
        self.map_mut().history.seal();
    }

    /// The table of texts the data workspace shows.
    pub fn text_doc(&self) -> Option<&crate::project::TextDoc> {
        let name = self.data.text.as_deref()?;
        self.project.texts.iter().find(|doc| doc.name == name)
    }

    pub fn text_doc_mut(&mut self) -> Option<&mut crate::project::TextDoc> {
        let name = self.data.text.as_deref()?;
        self.project.texts.iter_mut().find(|doc| doc.name == name)
    }

    /// The table the data workspace shows.
    fn table_doc(&self) -> Option<&crate::project::TableDoc> {
        let name = self.data.table.as_deref()?;
        self.project.tables.iter().find(|doc| doc.name == name)
    }

    /// The interface the ui workspace shows.
    pub fn ui_doc(&self) -> Option<&crate::project::UiDoc> {
        let name = self.ui_edit.doc.as_deref()?;
        self.project.interfaces.iter().find(|doc| doc.name == name)
    }

    pub fn ui_doc_mut(&mut self) -> Option<&mut crate::project::UiDoc> {
        let name = self.ui_edit.doc.as_deref()?;
        (self.project.interfaces.iter_mut()).find(|doc| doc.name == name)
    }

    /// Shows an interface in the ui workspace.
    pub fn open_interface(&mut self, index: usize) {
        let Some(doc) = self.project.interfaces.get(index) else {
            return;
        };
        if self.ui_edit.doc.as_deref() != Some(doc.name.as_str()) {
            self.ui_edit.close();
            self.ui_edit.doc = Some(doc.name.clone());
        }
        self.workspace = Workspace::Ui;
    }

    /// The sheet the sprites workspace shows.
    pub fn sheet_doc(&self) -> Option<&crate::project::SheetDoc> {
        let name = self.sheet.doc.as_deref()?;
        self.project.sheets.iter().find(|doc| doc.name == name)
    }

    pub fn sheet_doc_mut(&mut self) -> Option<&mut crate::project::SheetDoc> {
        let name = self.sheet.doc.as_deref()?;
        (self.project.sheets.iter_mut()).find(|doc| doc.name == name)
    }

    /// Shows a sheet in the sprites workspace.
    pub fn open_sheet(&mut self, index: usize) {
        let Some(doc) = self.project.sheets.get(index) else {
            return;
        };
        if self.sheet.doc.as_deref() != Some(doc.name.as_str()) {
            self.sheet.close();
            self.sheet.doc = Some(doc.name.clone());
        }
        self.workspace = Workspace::Sprites;
    }

    /// Changes the open sheet as one undo step.
    pub fn set_sheet(&mut self, after: mge_format::SpriteSheetDef, coalesce: bool) {
        let Some(doc) = self.sheet_doc_mut() else {
            return;
        };
        if doc.def != after {
            doc.checkpoint(coalesce);
            doc.def = after;
            doc.touch();
        }
    }

    /// The effect the vfx workspace shows.
    pub fn effect_doc(&self) -> Option<&crate::project::EffectDoc> {
        let name = self.vfx.doc.as_deref()?;
        self.project.effects.iter().find(|doc| doc.name == name)
    }

    pub fn effect_doc_mut(&mut self) -> Option<&mut crate::project::EffectDoc> {
        let name = self.vfx.doc.as_deref()?;
        (self.project.effects.iter_mut()).find(|doc| doc.name == name)
    }

    /// Shows an effect in the vfx workspace.
    pub fn open_effect(&mut self, index: usize) {
        let Some(doc) = self.project.effects.get(index) else {
            return;
        };
        if self.vfx.doc.as_deref() != Some(doc.name.as_str()) {
            self.vfx.close();
            self.vfx.doc = Some(doc.name.clone());
        }
        self.vfx.restart = true;
        self.workspace = Workspace::Vfx;
    }

    fn table_doc_mut(&mut self) -> Option<&mut crate::project::TableDoc> {
        let name = self.data.table.as_deref()?;
        self.project.tables.iter_mut().find(|doc| doc.name == name)
    }

    /// The sound cue the inspector shows.
    pub fn cue_doc(&self) -> Option<&crate::project::CueDoc> {
        // a material takes the inspector first
        let name = self
            .selected_cue
            .as_deref()
            .filter(|_| self.selected_material.is_none())?;
        self.project.cues.iter().find(|doc| doc.name == name)
    }

    pub fn cue_doc_mut(&mut self) -> Option<&mut crate::project::CueDoc> {
        let name = self
            .selected_cue
            .as_deref()
            .filter(|_| self.selected_material.is_none())?;
        self.project.cues.iter_mut().find(|doc| doc.name == name)
    }

    pub fn can_undo(&self) -> bool {
        if self.workspace == Workspace::Ui {
            return self.ui_doc().is_some_and(|doc| doc.can_undo());
        }
        if self.workspace == Workspace::Vfx {
            return self.effect_doc().is_some_and(|doc| doc.can_undo());
        }
        if self.workspace == Workspace::Sprites {
            return self.sheet_doc().is_some_and(|doc| doc.can_undo());
        }
        if self.workspace == Workspace::Data {
            if let Some(doc) = self.text_doc() {
                return doc.can_undo();
            }
            return self.table_doc().is_some_and(|doc| doc.can_undo());
        }
        if self.workspace == Workspace::Ai {
            return self.behavior_doc().is_some_and(|doc| doc.can_undo());
        }
        if self.workspace == Workspace::Collider {
            return self.collider_doc().is_some_and(|doc| doc.can_undo());
        }
        if self.workspace == Workspace::Lod {
            return self.lod_doc().is_some_and(|doc| doc.can_undo());
        }
        if self.workspace == Workspace::Animation {
            if self.anim.machine.focus {
                return self.animator_doc().is_some_and(|doc| doc.can_undo());
            }
            if self.anim.rig_focus {
                return self.rig_doc().is_some_and(|doc| doc.history.can_undo());
            }
            return self.clip_doc().is_some_and(|doc| doc.can_undo());
        }
        if let Some(doc) = self.cue_doc() {
            return doc.can_undo();
        }
        self.map().history.can_undo() || self.project_history.undo_stamp().is_some()
    }

    pub fn can_redo(&self) -> bool {
        if self.workspace == Workspace::Ui {
            return self.ui_doc().is_some_and(|doc| doc.can_redo());
        }
        if self.workspace == Workspace::Vfx {
            return self.effect_doc().is_some_and(|doc| doc.can_redo());
        }
        if self.workspace == Workspace::Sprites {
            return self.sheet_doc().is_some_and(|doc| doc.can_redo());
        }
        if self.workspace == Workspace::Data {
            if let Some(doc) = self.text_doc() {
                return doc.can_redo();
            }
            return self.table_doc().is_some_and(|doc| doc.can_redo());
        }
        if self.workspace == Workspace::Ai {
            return self.behavior_doc().is_some_and(|doc| doc.can_redo());
        }
        if self.workspace == Workspace::Collider {
            return self.collider_doc().is_some_and(|doc| doc.can_redo());
        }
        if self.workspace == Workspace::Lod {
            return self.lod_doc().is_some_and(|doc| doc.can_redo());
        }
        if self.workspace == Workspace::Animation {
            if self.anim.machine.focus {
                return self.animator_doc().is_some_and(|doc| doc.can_redo());
            }
            if self.anim.rig_focus {
                return self.rig_doc().is_some_and(|doc| doc.history.can_redo());
            }
            return self.clip_doc().is_some_and(|doc| doc.can_redo());
        }
        if let Some(doc) = self.cue_doc() {
            return doc.can_redo();
        }
        self.map().history.can_redo() || self.project_history.redo_stamp().is_some()
    }

    /// Takes back the newest step, of the open document or of the project.
    pub fn undo(&mut self) {
        if self.workspace == Workspace::Ui {
            if let Some(doc) = self.ui_doc_mut() {
                doc.undo();
            }
            return;
        }
        if self.workspace == Workspace::Vfx {
            if let Some(doc) = self.effect_doc_mut() {
                doc.undo();
            }
            return;
        }
        if self.workspace == Workspace::Sprites {
            if let Some(doc) = self.sheet_doc_mut() {
                doc.undo();
            }
            return;
        }
        if self.workspace == Workspace::Data {
            if let Some(doc) = self.text_doc_mut() {
                doc.undo();
            } else if let Some(doc) = self.table_doc_mut() {
                doc.undo();
            }
            return;
        }
        if self.workspace == Workspace::Ai {
            if let Some(doc) = self.behavior_doc_mut() {
                doc.undo();
            }
            self.behavior.picked = None;
            self.behavior.linking = None;
            return;
        }
        // the collider workspace keeps its own steps per file
        if self.workspace == Workspace::Collider {
            if let Some(doc) = self.collider_doc_mut() {
                doc.undo();
            }
            self.collider.vertex = None;
            return;
        }
        if self.workspace == Workspace::Lod {
            if let Some(doc) = self.lod_doc_mut() {
                doc.undo();
            }
            return;
        }
        if self.workspace == Workspace::Animation {
            if self.anim.machine.focus {
                if let Some(doc) = self.animator_doc_mut() {
                    doc.undo();
                }
                self.anim.machine.picked = None;
                return;
            }
            if self.anim.rig_focus {
                if let Some(doc) = self.rig_doc_mut() {
                    doc.undo();
                }
                return;
            }
            if let Some(doc) = self.clip_doc_mut() {
                doc.undo();
            }
            self.anim.keys.clear();
            self.anim.curve_keys.clear();
            self.anim.event = None;
            return;
        }
        if let Some(doc) = self.cue_doc_mut() {
            doc.undo();
            return;
        }
        self.undo_scene();
    }

    /// Takes back the newest step of the open map or of the project,
    /// whatever workspace is shown. Answers whether there was one.
    pub fn undo_scene(&mut self) -> bool {
        // a stroke that is still drawn becomes a step first
        self.end_stroke();
        self.close_group();
        if self.project_history.undo_stamp() > self.map().history.undo_stamp() {
            let Some(edit) = self.project_history.undo() else {
                return false;
            };
            self.put_project(&edit, false);
            return true;
        }
        let map = self.map_mut();
        let Some(edit) = map.history.undo(&mut map.def, &mut map.field).cloned() else {
            return false;
        };
        self.request(&edit);
        self.drop_stale_selection();
        true
    }

    pub fn redo(&mut self) {
        if self.workspace == Workspace::Ui {
            if let Some(doc) = self.ui_doc_mut() {
                doc.redo();
            }
            return;
        }
        if self.workspace == Workspace::Vfx {
            if let Some(doc) = self.effect_doc_mut() {
                doc.redo();
            }
            return;
        }
        if self.workspace == Workspace::Sprites {
            if let Some(doc) = self.sheet_doc_mut() {
                doc.redo();
            }
            return;
        }
        if self.workspace == Workspace::Data {
            if let Some(doc) = self.text_doc_mut() {
                doc.redo();
            } else if let Some(doc) = self.table_doc_mut() {
                doc.redo();
            }
            return;
        }
        if self.workspace == Workspace::Ai {
            if let Some(doc) = self.behavior_doc_mut() {
                doc.redo();
            }
            self.behavior.picked = None;
            self.behavior.linking = None;
            return;
        }
        if self.workspace == Workspace::Collider {
            if let Some(doc) = self.collider_doc_mut() {
                doc.redo();
            }
            self.collider.vertex = None;
            return;
        }
        if self.workspace == Workspace::Lod {
            if let Some(doc) = self.lod_doc_mut() {
                doc.redo();
            }
            return;
        }
        if self.workspace == Workspace::Animation {
            if self.anim.machine.focus {
                if let Some(doc) = self.animator_doc_mut() {
                    doc.redo();
                }
                self.anim.machine.picked = None;
                return;
            }
            if self.anim.rig_focus {
                if let Some(doc) = self.rig_doc_mut() {
                    doc.redo();
                }
                return;
            }
            if let Some(doc) = self.clip_doc_mut() {
                doc.redo();
            }
            self.anim.keys.clear();
            self.anim.curve_keys.clear();
            self.anim.event = None;
            return;
        }
        if let Some(doc) = self.cue_doc_mut() {
            doc.redo();
            return;
        }
        self.redo_scene();
    }

    /// Brings back a step of the open map or of the project, whatever
    /// workspace is shown. Answers whether there was one.
    /// The steps of the open map or prefab and of the project, see
    /// [`crate::history::timeline`].
    pub fn timeline(&self) -> (Vec<crate::history::Step>, Vec<crate::history::Step>) {
        let (mut undo, mut redo) =
            crate::history::timeline(&self.map().history, &self.project_history);
        for (_, label, (done, undone)) in self.own_docs() {
            let step = |stamp: &u64| crate::history::Step {
                stamp: *stamp,
                label: label.clone(),
                project: true,
            };
            undo.extend(done.iter().map(step));
            redo.extend(undone.iter().map(step));
        }
        undo.sort_by_key(|step| step.stamp);
        redo.sort_by_key(|step| step.stamp);
        (undo, redo)
    }

    /// The documents with steps of their own and their stamps, see [`Snapshots::stamps`].
    ///
    /// [`Snapshots::stamps`]: crate::history::Snapshots::stamps
    fn own_docs(&self) -> Vec<(Own, String, (&[u64], &[u64]))> {
        let project = &self.project;
        let mut docs = Vec::new();
        macro_rules! own {
            ($list:ident, $own:ident, $what:literal) => {
                for (index, doc) in project.$list.iter().enumerate() {
                    let stamps = doc.stamps();
                    if !stamps.0.is_empty() || !stamps.1.is_empty() {
                        let label = format!(concat!("Change ", $what, " {}"), doc.name);
                        docs.push((Own::$own(index), label, stamps));
                    }
                }
            };
        }
        own!(tables, Table, "table");
        own!(interfaces, Interface, "interface");
        own!(cues, Cue, "cue");
        own!(effects, Effect, "effect");
        own!(sheets, Sheet, "sheet");
        own!(texts, Text, "texts");
        docs
    }

    /// Takes back or brings back a step of a document with steps of its own.
    fn own_step(&mut self, own: Own, forward: bool) {
        let project = &mut self.project;
        macro_rules! step {
            ($list:ident, $index:expr) => {
                if let Some(doc) = project.$list.get_mut($index) {
                    match forward {
                        true => doc.redo(),
                        false => doc.undo(),
                    }
                }
            };
        }
        match own {
            Own::Table(index) => step!(tables, index),
            Own::Interface(index) => step!(interfaces, index),
            Own::Cue(index) => step!(cues, index),
            Own::Effect(index) => step!(effects, index),
            Own::Sheet(index) => step!(sheets, index),
            Own::Text(index) => step!(texts, index),
        }
    }

    /// Takes back the steps of a document with steps of its own from `mark` on for good.
    fn own_drop(&mut self, own: Own, mark: u64) {
        let project = &mut self.project;
        macro_rules! drop {
            ($list:ident, $index:expr) => {
                if let Some(doc) = project.$list.get_mut($index) {
                    doc.drop_after(mark);
                }
            };
        }
        match own {
            Own::Table(index) => drop!(tables, index),
            Own::Interface(index) => drop!(interfaces, index),
            Own::Cue(index) => drop!(cues, index),
            Own::Effect(index) => drop!(effects, index),
            Own::Sheet(index) => drop!(sheets, index),
            Own::Text(index) => drop!(texts, index),
        }
    }

    /// Takes back the newest step of all, of whichever document it is.
    fn undo_newest(&mut self) -> bool {
        let scene = (self.project_history.undo_stamp()).max(self.map().history.undo_stamp());
        let own = (self.own_docs().into_iter())
            .filter_map(|(own, _, (done, _))| done.last().map(|stamp| (*stamp, own)))
            .max();
        match own {
            Some((stamp, own)) if Some(stamp) > scene => {
                self.own_step(own, false);
                true
            }
            _ => self.undo_scene(),
        }
    }

    /// Brings back the oldest step that was taken back, of whichever document it is.
    fn redo_oldest(&mut self) -> bool {
        let scene = match (
            self.project_history.redo_stamp(),
            self.map().history.redo_stamp(),
        ) {
            (Some(one), Some(other)) => Some(one.min(other)),
            (one, other) => one.or(other),
        };
        let own = (self.own_docs().into_iter())
            .filter_map(|(own, _, (_, undone))| undone.last().map(|stamp| (*stamp, own)))
            .min();
        match own {
            Some((stamp, own)) if scene.is_none_or(|scene| stamp < scene) => {
                self.own_step(own, true);
                true
            }
            _ => self.redo_scene(),
        }
    }

    /// Takes back or brings back steps until the step `stamp` is the newest
    /// one done, `None` takes back every step. Answers how many steps moved.
    pub fn step_to(&mut self, stamp: Option<u64>) -> usize {
        let (undo, redo) = self.timeline();
        let back = undo.iter().filter(|step| Some(step.stamp) > stamp).count();
        let forward = redo
            .iter()
            .take_while(|step| Some(step.stamp) <= stamp)
            .count();
        let mut moved = 0;
        for _ in 0..back {
            if !self.undo_newest() {
                break;
            }
            moved += 1;
        }
        for _ in 0..forward {
            if !self.redo_oldest() {
                break;
            }
            moved += 1;
        }
        moved
    }

    pub fn redo_scene(&mut self) -> bool {
        self.end_stroke();
        self.close_group();
        // the oldest step that was taken back comes back first
        let project = self.project_history.redo_stamp();
        let map = self.map().history.redo_stamp();
        if project.is_some() && map.is_none_or(|map| project < Some(map)) {
            let Some(edit) = self.project_history.redo() else {
                return false;
            };
            self.put_project(&edit, true);
            return true;
        }
        let map = self.map_mut();
        let Some(edit) = map.history.redo(&mut map.def, &mut map.field).cloned() else {
            return false;
        };
        self.request(&edit);
        self.drop_stale_selection();
        true
    }

    /// Changes a material, the preview reloads it.
    pub fn set_material(&mut self, index: usize, after: MaterialDef) {
        let material = &self.project.materials[index];
        if material.def == after {
            return;
        }
        let edit = ProjectEdit::Material {
            path: material.path.clone(),
            before: Box::new(material.def.clone()),
            after: Box::new(after),
        };
        self.put_project(&edit, true);
        self.record_project(edit);
    }

    pub fn set_default_map(&mut self, after: Option<String>) {
        let before = self.project.world.default_map.clone();
        if before != after {
            let edit = ProjectEdit::DefaultMap { before, after };
            self.put_project(&edit, true);
            self.record_project(edit);
        }
    }

    /// Makes what changed of the settings of the world since `before` a step of undo.
    /// The lists of documents follow their own steps.
    pub fn record_world(&mut self, before: WorldDef) {
        self.record_world_since(before, u64::MAX);
    }

    /// Like `record_world`, cues that got a step from `mark` on
    /// (see [`crate::history::next_stamp`]) are part of it.
    pub fn record_world_since(&mut self, before: WorldDef, mark: u64) {
        let after = settings_of(&self.project.world, &before);
        let mut cues = Vec::new();
        for doc in &mut self.project.cues {
            if let Some(old) = doc.forget_after(mark) {
                cues.push((doc.path.clone(), old, doc.def.clone()));
            }
        }
        if after != before || !cues.is_empty() {
            self.project.world_dirty = true;
            let edit = ProjectEdit::World {
                before: Box::new(before),
                after: Box::new(after),
                cues,
            };
            self.record_project(edit);
        }
    }

    /// An import brought `paths` into the project, a step of undo.
    pub fn record_import(&mut self, paths: Vec<String>) {
        self.record_project(ProjectEdit::Imported { paths, taken: None });
    }

    fn record_project(&mut self, edit: ProjectEdit) {
        self.project_history.push(edit);
        self.map_mut().history.clear_redo();
    }

    /// Writes one side of a project edit into the project.
    fn put_project(&mut self, edit: &ProjectEdit, forward: bool) {
        match edit {
            ProjectEdit::Material {
                path,
                before,
                after,
            } => {
                // the material may have been deleted since
                let Some(index) = self.project.materials.iter().position(|m| m.path == *path)
                else {
                    return;
                };
                let def = if forward { after } else { before };
                let old = &self.project.materials[index].def;
                // both swap the kind of material the preview has to spawn
                let shader_swapped =
                    def.base().needs_surface_shader() != old.base().needs_surface_shader();
                if std::mem::discriminant(&**def) != std::mem::discriminant(old) || shader_swapped {
                    self.rebuild_after_reload = true;
                }
                self.project.set_material(index, (**def).clone());
            }
            ProjectEdit::DefaultMap { before, after } => {
                self.project.world.default_map = if forward { after } else { before }.clone();
                self.project.world_dirty = true;
            }
            ProjectEdit::Imported { taken, .. } if forward => {
                let Some(taken) = taken else { return };
                if let Err(error) = self.project.bring_back(taken) {
                    self.status = format!("could not bring the import back: {error}");
                }
                self.sync = Sync::Rebuild;
            }
            ProjectEdit::Imported { paths, .. } => {
                let before = self.project.begin_trash(self.project.trash_slot());
                let result = self.delete_now(&Doomed::Paths(paths.clone()));
                (self.project.world.imports).retain(|file, _| !paths.contains(&file.0));
                self.project.world_dirty = true;
                let taken = self.project.end_trash(before).map(Box::new);
                if let Some(ProjectEdit::Imported {
                    paths: next,
                    taken: kept,
                }) = self.project_history.next_mut()
                    && next == paths
                {
                    *kept = taken;
                }
                if let Err(error) = result {
                    self.status = format!("could not take the import back: {error}");
                }
                self.sync = Sync::Rebuild;
            }
            ProjectEdit::Renamed { kind, from, to } => {
                let (now, then) = if forward { (from, to) } else { (to, from) };
                self.rename_back(*kind, now, then);
            }
            ProjectEdit::World {
                before,
                after,
                cues,
            } => {
                let side = if forward { after } else { before };
                self.project.world = settings_of(side, &self.project.world);
                for (path, old, new) in cues {
                    if let Some(doc) = self.project.cues.iter_mut().find(|doc| doc.path == *path) {
                        doc.def = if forward { new.clone() } else { old.clone() };
                        doc.dirty = true;
                    }
                }
                self.project.world_dirty = true;
                self.project.touch();
            }
            ProjectEdit::Deleted { again, taken, .. } if forward => {
                let before = self.project.begin_trash(taken.slot.clone());
                let result = match again {
                    Again::Paths(paths) => self.delete_now(&Doomed::Paths(paths.clone())),
                    Again::Map(name) => {
                        let index = self.project.maps.iter().position(|map| map.name == *name);
                        index.map_or(Ok(()), |index| self.remove_map_at(index))
                    }
                };
                let renewed = self.project.end_trash(before);
                if let Some(ProjectEdit::Deleted { taken, .. }) = self.project_history.last_mut()
                    && let Some(renewed) = renewed
                {
                    **taken = renewed;
                }
                if let Err(error) = result {
                    self.status = format!("could not delete again: {error}");
                }
                self.sync = Sync::Rebuild;
            }
            ProjectEdit::Deleted { taken, label, .. } => {
                let open_map = self.project.maps[self.active_map].name.clone();
                let open_prefab = (self.active_prefab)
                    .and_then(|index| self.project.prefabs.get(index))
                    .map(|doc| doc.path.clone());
                let material = (self.selected_material)
                    .and_then(|index| self.project.materials.get(index))
                    .map(|doc| doc.path.clone());
                if let Err(error) = self.project.bring_back(taken) {
                    self.status = format!("could not take back {label}: {error}");
                }
                // documents came back in their places, the open ones keep theirs
                if let Some(index) = self
                    .project
                    .maps
                    .iter()
                    .position(|map| map.name == open_map)
                {
                    self.active_map = index;
                }
                self.active_prefab = open_prefab
                    .and_then(|path| self.project.prefabs.iter().position(|doc| doc.path == path));
                self.selected_material = material.and_then(|path| {
                    self.project
                        .materials
                        .iter()
                        .position(|doc| doc.path == path)
                });
                self.shown_maps.clear();
                self.sync = Sync::Rebuild;
            }
        }
    }

    /// Whether the edited document can have a terrain: maps in 3d only.
    pub fn terrain_allowed(&self) -> bool {
        self.active_prefab.is_none() && self.map().def.kind == MapKind::D3
    }

    pub fn terrain(&self) -> Option<&TerrainDef> {
        self.map().def.terrain.as_ref()
    }

    pub fn field(&self) -> &TerrainField {
        &self.map().field
    }

    /// The tiles for editing. Wrap changes in `begin_stroke` and `end_stroke`
    /// or use `edit_terrain`, otherwise they cannot be undone.
    pub fn field_mut(&mut self) -> &mut TerrainField {
        // the tiles are not part of what the revision stands for
        &mut self.doc_mut().field
    }

    pub fn begin_stroke(&mut self) {
        self.field_mut().begin();
    }

    /// Turns everything since `begin_stroke` into one undo step.
    pub fn end_stroke(&mut self) {
        let patch = self.field_mut().finish();
        if !patch.is_empty() {
            self.record(Edit::Terrain(patch), false);
        }
    }

    /// Changes tiles as one undo step.
    pub fn edit_terrain(&mut self, edit: impl FnOnce(&mut TerrainField)) {
        self.begin_stroke();
        edit(self.field_mut());
        self.end_stroke();
    }

    /// Changes layers, scatter kinds or sizes of the terrain.
    pub fn set_terrain(&mut self, after: TerrainDef, coalesce: bool) {
        let Some(before) = self.terrain() else {
            return;
        };
        if *before != after {
            let edit = Edit::TerrainDef {
                before: Some(Box::new(before.clone())),
                after: Some(Box::new(after)),
            };
            self.apply(edit, coalesce);
        }
    }

    pub fn sky(&self) -> Option<&SkyDef> {
        self.map().def.sky.as_ref()
    }

    /// Only maps in 3d have a sky.
    pub fn sky_allowed(&self) -> bool {
        self.active_prefab.is_none() && self.map().def.kind == MapKind::D3
    }

    /// Changes, adds or removes the sky of the map.
    pub fn set_sky(&mut self, after: Option<SkyDef>, coalesce: bool) {
        if !self.sky_allowed() || self.sky() == after.as_ref() {
            return;
        }
        let edit = Edit::Sky {
            before: self.sky().cloned().map(Box::new),
            after: after.map(Box::new),
        };
        self.apply(edit, coalesce);
    }

    /// Gives the map a sky. A sun that is already placed keeps lighting the
    /// map, the first sun of the sky moves it from then on.
    pub fn create_sky(&mut self, mut sky: SkyDef) {
        let placed = self
            .map()
            .def
            .entities
            .iter()
            .find(|entity| mge_format::is_directional(&entity.components))
            .map(|entity| entity.id);
        let sun = sky
            .bodies
            .iter_mut()
            .find(|body| body.kind() == SkyBodyKind::Sun);
        if let (Some(entity), Some(sun)) = (placed, sun) {
            sun.light = BodyLight::Linked {
                entity,
                dim: true,
                tint: true,
            };
        }
        self.sky_hour = sky.cycle.start_hour.rem_euclid(24.0);
        self.set_sky(Some(sky), false);
    }

    /// Gives the map a terrain with one flat tile around the origin.
    pub fn create_terrain(&mut self, def: TerrainDef) {
        if !self.terrain_allowed() || self.terrain().is_some() {
            return;
        }
        let map = self.map_mut();
        map.def.terrain = Some(def.clone());
        map.settle_terrain(&[]);
        map.field.begin();
        for coord in [
            IVec2::new(-1, -1),
            IVec2::new(0, -1),
            IVec2::new(-1, 0),
            IVec2::ZERO,
        ] {
            map.field.ensure(coord);
        }
        let patch = map.field.finish();
        let edit = Edit::Group(vec![
            Edit::TerrainDef {
                before: None,
                after: Some(Box::new(def)),
            },
            Edit::Terrain(patch),
        ]);
        self.record(edit, false);
    }

    /// Removes a layer together with everything painted with it.
    pub fn remove_terrain_layer(&mut self, index: usize) {
        let Some(before) = self.terrain().cloned() else {
            return;
        };
        if index >= before.layers.len() {
            return;
        }
        let mut after = before.clone();
        after.layers.remove(index);
        // what grows on the layer goes with it, the layers above move down
        after
            .cover
            .retain(|cover| usize::from(cover.layer) != index);
        for cover in &mut after.cover {
            if usize::from(cover.layer) > index {
                cover.layer -= 1;
            }
        }
        self.terraform.layer = 0;
        let map = self.map_mut();
        map.field.begin();
        brush::remove_layer(&mut map.field, index as u8);
        let patch = map.field.finish();
        map.def.terrain = Some(after.clone());
        let edit = Edit::Group(vec![
            Edit::Terrain(patch),
            Edit::TerrainDef {
                before: Some(Box::new(before)),
                after: Some(Box::new(after)),
            },
        ]);
        self.record(edit, false);
    }

    /// Removes an object kind together with everything placed of it.
    pub fn remove_scatter_kind(&mut self, index: usize) {
        let Some(before) = self.terrain().cloned() else {
            return;
        };
        if index >= before.scatter.len() {
            return;
        }
        let mut after = before.clone();
        after.scatter.remove(index);
        self.terraform.scatter_kind = 0;
        let map = self.map_mut();
        map.field.begin();
        brush::remove_scatter_kind(&mut map.field, index as u16);
        let patch = map.field.finish();
        map.def.terrain = Some(after.clone());
        let edit = Edit::Group(vec![
            Edit::Terrain(patch),
            Edit::TerrainDef {
                before: Some(Box::new(before)),
                after: Some(Box::new(after)),
            },
        ]);
        self.record(edit, false);
    }

    /// Whether the viewport belongs to the terrain brushes.
    /// Whether a workspace that shows a single model owns the viewport.
    pub fn staging(&self) -> bool {
        matches!(
            self.workspace,
            Workspace::Collider
                | Workspace::Lod
                | Workspace::Animation
                | Workspace::Data
                | Workspace::Ui
                | Workspace::Vfx
                | Workspace::Sprites
                | Workspace::Ai
        )
    }

    pub fn terraforming(&self) -> bool {
        self.workspace == Workspace::Terraform
    }

    /// Removes the terrain with all its tiles.
    pub fn remove_terrain(&mut self) {
        let Some(before) = self.terrain().cloned() else {
            return;
        };
        let map = self.map_mut();
        map.field.begin();
        for coord in map.field.coords() {
            map.field.remove(coord);
        }
        let patch = map.field.finish();
        map.def.terrain = None;
        let edit = Edit::Group(vec![
            Edit::Terrain(patch),
            Edit::TerrainDef {
                before: Some(Box::new(before)),
                after: None,
            },
        ]);
        self.record(edit, false);
    }

    /// Field of view and depth of field of the selected camera, if it has both.
    pub fn selected_lens(&self) -> Option<(f32, DepthOfFieldDef)> {
        let entity = self.entity(self.selection?)?;
        let fov = entity.components.iter().find_map(|c| match c {
            ComponentDef::Camera(CameraDef::Perspective { fov_y }) => Some(*fov_y),
            _ => None,
        })?;
        let dof = entity.components.iter().find_map(|c| match c {
            ComponentDef::DepthOfField(dof) => Some(*dof),
            _ => None,
        })?;
        Some((fov, dof))
    }

    /// The collider the gizmo moves, if one is picked inside the selection.
    pub fn selected_collider(&self) -> Option<&ColliderDef> {
        let entity = self.entity(self.selection?)?;
        match entity.components.get(self.sub_selection?)? {
            ComponentDef::Collider(collider) => Some(collider),
            _ => None,
        }
    }

    /// Position of the grabbed collider among the colliders of its entity.
    pub fn selected_slot(&self) -> Option<usize> {
        self.selected_collider()?;
        let entity = self.entity(self.selection?)?;
        let before = &entity.components[..self.sub_selection?];
        Some(
            before
                .iter()
                .filter(|component| matches!(component, ComponentDef::Collider(_)))
                .count(),
        )
    }

    fn drop_stale_selection(&mut self) {
        if self.selection.is_some_and(|id| self.entity(id).is_none()) {
            self.selection = None;
        }
        if self.selected_collider().is_none() {
            self.sub_selection = None;
        }
    }

    /// Replaces an entity if `after` differs from the document.
    pub fn set_entity(&mut self, after: EntityDef, coalesce: bool) {
        let Some(before) = self.entity(after.id) else {
            return;
        };
        if *before == after {
            return;
        }
        let edit = Edit::Entity {
            before: Box::new(before.clone()),
            after: Box::new(after),
        };
        self.apply(edit, coalesce);
    }

    /// Replaces the entities that differ from the document, as one step.
    pub fn set_entities(&mut self, afters: Vec<EntityDef>, coalesce: bool) {
        let mut edits: Vec<Edit> = afters
            .into_iter()
            .filter_map(|after| {
                let before = self.entity(after.id)?;
                (*before != after).then(|| Edit::Entity {
                    before: Box::new(before.clone()),
                    after: Box::new(after),
                })
            })
            .collect();
        match edits.len() {
            0 => {}
            1 => self.apply(edits.remove(0), coalesce),
            _ => self.apply(Edit::Group(edits), coalesce),
        }
    }

    pub fn set_settings(&mut self, after: MapSettings) {
        let before = self.map().def.settings;
        if before != after {
            let (before, after) = (Box::new(before), Box::new(after));
            self.apply(Edit::Settings { before, after }, false);
        }
    }

    /// Changes, adds or removes the sea of the map.
    pub fn set_sea(&mut self, after: Option<mge_format::SeaDef>, coalesce: bool) {
        let before = self.map().def.sea.clone();
        if before != after {
            let (before, after) = (before.map(Box::new), after.map(Box::new));
            self.apply(Edit::Sea { before, after }, coalesce);
        }
    }

    pub fn set_nav(&mut self, after: mge_format::NavSettingsDef) {
        let before = self.map().def.nav.clone();
        if before != after {
            let (before, after) = (Box::new(before), Box::new(after));
            self.apply(Edit::Nav { before, after }, false);
        }
    }

    /// Adds an entity and selects it.
    pub fn add_entity(
        &mut self,
        name: &str,
        parent: Option<EntityId>,
        components: Vec<ComponentDef>,
    ) -> EntityId {
        let id = self.map().def.next_entity_id();
        let mut entity = EntityDef::new(id, self.unique_name(name));
        entity.parent = parent;
        entity.components = components;
        self.apply(Edit::Add(vec![entity]), false);
        self.selection = Some(id);
        id
    }

    /// Removes an entity together with its descendants.
    pub fn delete(&mut self, id: EntityId) {
        self.delete_all(&[id]);
    }

    /// Deletes entities with everything below them.
    pub fn delete_all(&mut self, ids: &[EntityId]) {
        let all = self.subtrees(ids);
        let removed: Vec<(usize, EntityDef)> = self
            .map()
            .def
            .entities
            .iter()
            .enumerate()
            .filter(|(_, entity)| all.contains(&entity.id))
            .map(|(index, entity)| (index, entity.clone()))
            .collect();
        if removed.is_empty() {
            return;
        }
        self.apply(Edit::Remove(removed), false);
        self.picked.clear();
        self.drop_stale_selection();
    }

    /// Copies an entity together with its descendants and selects the copy.
    pub fn duplicate(&mut self, id: EntityId) {
        self.duplicate_all(&[id]);
    }

    /// Copies entities with everything below them next to the originals.
    pub fn duplicate_all(&mut self, ids: &[EntityId]) {
        let tops = self.tops(ids);
        let all = self.subtrees(&tops);
        let entities = &self.map().def.entities;
        let first = next_entity_id(entities).0;
        let sources: Vec<&EntityDef> = entities
            .iter()
            .filter(|entity| all.contains(&entity.id))
            .collect();
        let new: HashMap<EntityId, EntityId> = sources
            .iter()
            .zip(first..)
            .map(|(entity, id)| (entity.id, EntityId(id)))
            .collect();
        let mut given = HashSet::new();
        let copies: Vec<EntityDef> = sources
            .iter()
            .map(|source| {
                let mut copy = (*source).clone();
                copy.id = new[&source.id];
                if tops.contains(&source.id) {
                    copy.name = self.unique_name_besides(&source.name, &given);
                    given.insert(copy.name.clone());
                } else {
                    copy.parent = source.parent.map(|parent| new[&parent]);
                }
                point_at_copies(&mut copy, &new);
                copy
            })
            .collect();
        if copies.is_empty() {
            return;
        }
        let roots: Vec<EntityId> = tops.iter().map(|id| new[id]).collect();
        self.apply(Edit::Add(copies), false);
        self.select_all(roots.iter().copied(), roots.first().copied());
    }

    /// The selection and what is picked along with it, in document order.
    pub fn chosen(&self) -> Vec<EntityId> {
        let Some(selection) = self.selection else {
            return Vec::new();
        };
        if !self.picked.contains(&selection) {
            return vec![selection];
        }
        let entities = &self.map().def.entities;
        entities
            .iter()
            .map(|entity| entity.id)
            .filter(|id| self.picked.contains(id))
            .collect()
    }

    /// Picks several entities, `main` is the one the inspector shows.
    /// Adds an entity to the selection, or takes it out when it is in it.
    pub fn toggle_selected(&mut self, id: EntityId) {
        let mut ids = self.chosen();
        match ids.iter().position(|other| *other == id) {
            Some(at) => {
                ids.remove(at);
                let main = ids.last().copied();
                self.select_all(ids, main);
            }
            None => {
                ids.push(id);
                self.select_all(ids, Some(id));
            }
        }
    }

    pub fn select_all(&mut self, ids: impl IntoIterator<Item = EntityId>, main: Option<EntityId>) {
        self.select(main);
        self.picked = ids.into_iter().collect();
    }

    /// `ids` without those that sit below another one of them.
    pub fn tops(&self, ids: &[EntityId]) -> Vec<EntityId> {
        let entities = &self.map().def.entities;
        let parents: HashMap<EntityId, Option<EntityId>> = entities
            .iter()
            .map(|entity| (entity.id, entity.parent))
            .collect();
        let picked: HashSet<EntityId> = ids.iter().copied().collect();
        entities
            .iter()
            .map(|entity| entity.id)
            .filter(|id| picked.contains(id))
            .filter(|id| {
                let mut above = parents[id];
                // a broken file could hold a loop
                for _ in 0..entities.len() {
                    let Some(parent) = above else {
                        break;
                    };
                    if picked.contains(&parent) {
                        return false;
                    }
                    above = parents.get(&parent).copied().flatten();
                }
                true
            })
            .collect()
    }

    /// Entities with everything below them.
    /// The entities the viewport does not show: the hidden ones and what is
    /// below them.
    pub fn unseen(&self) -> HashSet<EntityId> {
        self.below(&self.outline.hidden, None)
    }

    /// The entities the viewport does not pick: hidden or locked.
    pub fn untouchable(&self) -> HashSet<EntityId> {
        self.below(&self.outline.hidden, Some(&self.outline.locked))
    }

    fn below(
        &self,
        one: &HashSet<EntityId>,
        other: Option<&HashSet<EntityId>>,
    ) -> HashSet<EntityId> {
        let ids: Vec<EntityId> = (one.iter())
            .chain(other.into_iter().flatten())
            .copied()
            .collect();
        match ids.is_empty() {
            true => HashSet::new(),
            false => self.subtrees(&ids),
        }
    }

    /// Hides entities in the viewport or shows them again.
    pub fn set_hidden(&mut self, ids: &[EntityId], hidden: bool) {
        for id in ids {
            match hidden {
                true => self.outline.hidden.insert(*id),
                false => self.outline.hidden.remove(id),
            };
        }
    }

    /// Keeps the viewport from picking entities, or lets it again.
    pub fn set_locked(&mut self, ids: &[EntityId], locked: bool) {
        for id in ids {
            match locked {
                true => self.outline.locked.insert(*id),
                false => self.outline.locked.remove(id),
            };
        }
    }

    /// Another map has other entities behind the same ids.
    fn forget_hidden(&mut self) {
        self.outline.hidden.clear();
        self.outline.locked.clear();
    }

    pub fn subtrees(&self, ids: &[EntityId]) -> HashSet<EntityId> {
        let mut all = HashSet::new();
        for id in ids {
            if !all.contains(id) {
                all.extend(self.subtree(*id));
            }
        }
        all
    }

    /// Hangs entities below `parent` and in front of its child `before`, at
    /// the end without one. They stay where they are in the map.
    pub fn move_entities(
        &mut self,
        ids: &[EntityId],
        parent: Option<EntityId>,
        before: Option<EntityId>,
    ) {
        let tops = self.tops(ids);
        let Some(edit) = arrange(&self.map().def.entities, &tops, parent, before) else {
            return;
        };
        self.apply(edit, false);
        if let Some(parent) = parent {
            self.outline.closed.remove(&parent);
        }
    }

    /// Puts entities below a new empty one.
    pub fn group(&mut self, ids: &[EntityId]) {
        let tops = self.tops(ids);
        let Some(first) = tops.first().and_then(|id| self.entity(*id)) else {
            return;
        };
        // stays below the parent they share
        let parent = first.parent.filter(|parent| {
            tops.iter()
                .all(|id| self.entity(*id).is_some_and(|e| e.parent == Some(*parent)))
        });
        let mut entities = self.map().def.entities.clone();
        let id = next_entity_id(&entities);
        let mut group = EntityDef::new(id, self.unique_name("group"));
        group.parent = parent;
        entities.push(group.clone());
        let Some(moved) = arrange(&entities, &tops, Some(id), None) else {
            return;
        };
        self.apply(Edit::Group(vec![Edit::Add(vec![group]), moved]), false);
        self.select(Some(id));
    }

    /// `id` and everything below it.
    fn subtree(&self, id: EntityId) -> HashSet<EntityId> {
        let entities = &self.map().def.entities;
        let mut found = HashSet::from([id]);
        // parents may come after their children, so repeat until nothing is added
        loop {
            let before = found.len();
            for entity in entities {
                if entity.parent.is_some_and(|parent| found.contains(&parent)) {
                    found.insert(entity.id);
                }
            }
            if found.len() == before {
                return found;
            }
        }
    }

    pub(crate) fn unique_name(&self, base: &str) -> String {
        self.unique_name_besides(base, &HashSet::new())
    }

    /// A free name that is none of `given` either: names handed out to
    /// copies that are not in the map yet.
    pub(crate) fn unique_name_besides(&self, base: &str, given: &HashSet<String>) -> String {
        let taken: HashSet<&str> = (self.map().def.entities.iter())
            .map(|e| e.name.as_str())
            .chain(given.iter().map(String::as_str))
            .collect();
        if !taken.contains(base) {
            return base.to_owned();
        }
        let stem = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        (2..)
            .map(|n| format!("{stem}_{n}"))
            .find(|name| !taken.contains(name.as_str()))
            .expect("a free name always exists")
    }

    /// Saves on a thread, the status follows once it is through.
    pub fn save(&mut self) {
        // tests have no frames that would pick up the result
        if cfg!(test) {
            return self.save_now();
        }
        self.autosaved = false;
        self.quiet_save = false;
        self.project.start_save();
        if self.project.saving() {
            self.status = "saving…".to_owned();
        } else {
            self.saved(Ok(()));
        }
    }

    /// Saves on a thread and only reports what went wrong. For saves that
    /// follow every change, their lines would bury the message log.
    pub fn save_quietly(&mut self) {
        if cfg!(test) {
            return self.save_now();
        }
        self.autosaved = false;
        self.project.start_save();
        self.quiet_save = self.project.saving();
    }

    /// Saves and waits until everything is written.
    pub fn save_now(&mut self) {
        self.autosaved = false;
        self.quiet_save = false;
        let result = self.project.save();
        self.saved(result);
    }

    /// Picks up the end of a save, called once a frame.
    pub fn poll_save(&mut self) {
        if let Some(result) = self.project.poll_save() {
            self.saved(result);
        }
        if let Some(error) = self.project.save_failed.take() {
            self.status = format!("save failed: {error}");
        }
    }

    fn saved(&mut self, result: crate::project::Result<()>) {
        let quiet = std::mem::take(&mut self.quiet_save);
        self.status = match result {
            Ok(()) if quiet => std::mem::take(&mut self.status),
            Ok(()) if std::mem::take(&mut self.autosaved) => "saved automatically".to_owned(),
            Ok(()) => "saved".to_owned(),
            Err(error) => format!("save failed: {error}"),
        };
        let held = |doc: &&crate::project::ClipDoc| {
            doc.dirty && matches!(doc.disk, Disk::Changed | Disk::Broken)
        };
        let held = self.project.clips.iter().filter(held).count();
        if held > 0 {
            self.status = format!(
                "could not save {held} clip(s): their files were changed outside the editor, \
                 choose in the Animation tab which one stays"
            );
        }
    }
}

/// What the hierarchy tab keeps between frames.
#[derive(Default)]
pub struct Outline {
    pub query: String,
    /// Entities whose children are folded away.
    pub closed: HashSet<EntityId>,
    /// Entities without children whose colliders are shown.
    pub parts: HashSet<EntityId>,
    /// Where a range picked with shift starts.
    pub anchor: Option<EntityId>,
    /// Selection the tab showed last, a new one is scrolled to.
    pub seen: Option<EntityId>,
    pub focus_search: bool,
    /// Entities the viewport leaves out, with what is below them. Only the
    /// editor does: the game shows them.
    pub hidden: HashSet<EntityId>,
    /// Entities the viewport does not pick, with what is below them.
    pub locked: HashSet<EntityId>,
}

/// Where an entity is in the map, from its transform and those above it.
fn world(entities: &[EntityDef], id: EntityId) -> GlobalTransform {
    let mut chain = Vec::new();
    let mut above = Some(id);
    while let Some(id) = above
        && chain.len() <= entities.len()
    {
        let Some(entity) = entities.iter().find(|entity| entity.id == id) else {
            break;
        };
        chain.push(crate::preview::transform_of(&entity.transform));
        above = entity.parent;
    }
    chain
        .iter()
        .rev()
        .fold(GlobalTransform::IDENTITY, |world, local| {
            world.mul_transform(*local)
        })
}

/// The edit that hangs `ids` below `parent`, in front of `before`. None when
/// that would put an entity below itself or changes nothing.
fn arrange(
    entities: &[EntityDef],
    ids: &[EntityId],
    parent: Option<EntityId>,
    before: Option<EntityId>,
) -> Option<Edit> {
    let moving: HashSet<EntityId> = ids.iter().copied().collect();
    if before.is_some_and(|before| moving.contains(&before)) {
        return None;
    }
    let mut above = parent;
    for _ in 0..=entities.len() {
        let Some(id) = above else {
            break;
        };
        if moving.contains(&id) {
            return None;
        }
        above = entities.iter().find(|e| e.id == id).and_then(|e| e.parent);
    }
    let removed: Vec<(usize, EntityDef)> = entities
        .iter()
        .enumerate()
        .filter(|(_, entity)| moving.contains(&entity.id))
        .map(|(index, entity)| (index, entity.clone()))
        .collect();
    let rest: Vec<&EntityDef> = entities
        .iter()
        .filter(|entity| !moving.contains(&entity.id))
        .collect();
    let index = match before {
        Some(before) => rest.iter().position(|entity| entity.id == before)?,
        None => rest
            .iter()
            .rposition(|entity| entity.parent == parent)
            .map_or(rest.len(), |last| last + 1),
    };
    let base = parent.map_or(GlobalTransform::IDENTITY, |parent| world(entities, parent));
    let inserted: Vec<(usize, EntityDef)> = removed
        .iter()
        .enumerate()
        .map(|(offset, (_, entity))| {
            let mut entity = entity.clone();
            if entity.parent != parent {
                let local = world(entities, entity.id).reparented_to(&base);
                entity.transform.translation = local.translation;
                entity.transform.rotation = local.rotation;
                entity.transform.scale = local.scale;
                entity.parent = parent;
            }
            (index + offset, entity)
        })
        .collect();
    if removed.is_empty() || removed == inserted {
        return None;
    }
    Some(Edit::Group(vec![
        Edit::Remove(removed),
        Edit::Insert(inserted),
    ]))
}

/// References to copied entities follow to their copies, the others stay.
fn point_at_copies(copy: &mut EntityDef, ids: &HashMap<EntityId, EntityId>) {
    copy.visit_entities(&mut |reference| {
        if let Some(new) = reference.and_then(|old| ids.get(&old)) {
            *reference = Some(*new);
        }
    });
}

/// The settings of `from` with the documents and the start map of `lists`.
fn settings_of(from: &WorldDef, lists: &WorldDef) -> WorldDef {
    WorldDef {
        maps: lists.maps.clone(),
        prefabs: lists.prefabs.clone(),
        materials: lists.materials.clone(),
        documents: lists.documents.clone(),
        default_map: lists.default_map.clone(),
        imports: lists.imports.clone(),
        ..from.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{GameComponentDef, PropertyValue};

    /// An editor with a lamp and a switch that points at the lamp, twice.
    fn wired(name: &str) -> (Editor, std::path::PathBuf, EntityId, EntityId) {
        let root = std::env::temp_dir().join(format!("mge_editor_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let lamp = editor.add_entity("lamp", None, Vec::new());
        let switch = editor.add_entity("switch", None, Vec::new());
        let mut def = editor.entity(switch).unwrap().clone();
        let target = PropertyValue::Entity(Some(lamp));
        def.properties
            .insert("others".into(), PropertyValue::List(vec![target.clone()]));
        def.components.push(ComponentDef::Game(GameComponentDef {
            name: "Switch".into(),
            fields: [("target".to_owned(), target)].into(),
        }));
        editor.set_entity(def, false);
        (editor, root, lamp, switch)
    }

    #[test]
    fn what_is_hidden_or_locked_takes_what_is_below_it_along() {
        let (mut editor, root, lamp, switch) = wired("hidden");
        let shade = editor.add_entity("shade", Some(lamp), Vec::new());
        assert!(editor.unseen().is_empty() && editor.untouchable().is_empty());

        editor.set_hidden(&[lamp], true);
        editor.set_locked(&[switch], true);
        assert_eq!(editor.unseen(), HashSet::from([lamp, shade]));
        assert_eq!(editor.untouchable(), HashSet::from([lamp, shade, switch]));

        editor.set_hidden(&[lamp], false);
        assert!(editor.unseen().is_empty());
        assert_eq!(editor.untouchable(), HashSet::from([switch]));
        let _ = std::fs::remove_dir_all(root);
    }

    /// What the copies of the switch point at.
    fn targets(editor: &Editor, originals: &[EntityId]) -> Vec<Vec<Option<EntityId>>> {
        let entities = editor.map().def.entities.iter();
        let copies = entities
            .filter(|entity| entity.name.starts_with("switch") && !originals.contains(&entity.id));
        copies
            .map(|entity| {
                let mut entity = entity.clone();
                let mut seen = Vec::new();
                entity.visit_entities(&mut |id| seen.push(*id));
                seen
            })
            .collect()
    }

    #[test]
    fn paste_keeps_references_inside_the_copy() {
        let (mut editor, root, lamp, switch) = wired("refs_inside");
        editor.copy_all(&[lamp, switch]);
        editor.paste();
        let entities = &editor.map().def.entities;
        let new_lamp = entities
            .iter()
            .find(|entity| entity.name.starts_with("lamp") && entity.id != lamp)
            .unwrap()
            .id;
        // the copied switch switches the copied lamp
        assert_eq!(targets(&editor, &[switch]), [vec![Some(new_lamp); 2]]);
        // and so does a duplicate
        let before: Vec<EntityId> = editor.map().def.entities.iter().map(|e| e.id).collect();
        editor.duplicate_all(&[lamp, switch]);
        let entities = &editor.map().def.entities;
        let newest = entities
            .iter()
            .find(|entity| entity.name.starts_with("lamp") && !before.contains(&entity.id))
            .unwrap()
            .id;
        assert_eq!(targets(&editor, &before), [vec![Some(newest); 2]]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn paste_keeps_references_to_the_outside() {
        let (mut editor, root, lamp, switch) = wired("refs_outside");
        editor.copy(switch);
        editor.paste();
        assert_eq!(targets(&editor, &[switch]), [vec![Some(lamp); 2]]);
        let before: Vec<EntityId> = editor.map().def.entities.iter().map(|e| e.id).collect();
        editor.duplicate(switch);
        assert_eq!(targets(&editor, &before), [vec![Some(lamp); 2]]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_edit_gives_the_document_a_new_revision() {
        let root = std::env::temp_dir().join(format!("mge_editor_rev_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        // what the panels cache is found by the revision, and by the entity index
        let mut seen = vec![editor.map().revision()];
        let mut check = |editor: &Editor| {
            let revision = editor.map().revision();
            assert!(!seen.contains(&revision), "an edit kept the revision");
            seen.push(revision);
            let map = editor.map();
            for (at, entity) in map.def.entities.iter().enumerate() {
                assert_eq!(map.position(entity.id), Some(at));
            }
        };
        let car = editor.add_entity("car", None, Vec::new());
        check(&editor);
        let wheel = editor.add_entity("wheel", None, Vec::new());
        check(&editor);
        editor.move_entities(&[wheel], Some(car), None);
        check(&editor);
        assert_eq!(editor.entity(wheel).unwrap().parent, Some(car));
        editor.undo();
        check(&editor);
        assert_eq!(editor.entity(wheel).unwrap().parent, None);
        editor.redo();
        check(&editor);
        editor.delete(car);
        check(&editor);
        assert!(editor.entity(car).is_none() && editor.entity(wheel).is_none());
        editor.undo();
        check(&editor);
        assert!(editor.entity(wheel).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_moved_entity_stays_where_it_is() {
        let root = std::env::temp_dir().join(format!("mge_editor_move_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let base = editor.map().def.entities.len();
        let mut car = EntityDef::new(EntityId(50), "car");
        car.transform.translation = Vec3::new(10.0, 0.0, 0.0);
        car.transform.scale = Vec3::splat(2.0);
        let mut wheel = EntityDef::new(EntityId(51), "wheel");
        wheel.parent = Some(EntityId(50));
        let mut light = EntityDef::new(EntityId(52), "light");
        light.transform.translation = Vec3::new(12.0, 4.0, 0.0);
        editor.apply(Edit::Add(vec![car, wheel, light]), false);

        // below the car, in front of the wheel
        editor.move_entities(&[EntityId(52)], Some(EntityId(50)), Some(EntityId(51)));
        let entities = &editor.map().def.entities;
        let names: Vec<&str> = entities[base..].iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["car", "light", "wheel"]);
        let light = editor.entity(EntityId(52)).unwrap();
        assert_eq!(light.parent, Some(EntityId(50)));
        assert!(
            light
                .transform
                .translation
                .abs_diff_eq(Vec3::new(1.0, 2.0, 0.0), 1e-5)
        );
        let place = world(&editor.map().def.entities, EntityId(52)).translation();
        assert!(place.abs_diff_eq(Vec3::new(12.0, 4.0, 0.0), 1e-5));

        // not below itself, and nothing happens when nothing changes
        let before = editor.map().def.entities.clone();
        editor.move_entities(&[EntityId(50)], Some(EntityId(52)), None);
        editor.move_entities(&[EntityId(52)], Some(EntityId(50)), Some(EntityId(51)));
        assert_eq!(editor.map().def.entities, before);

        // a group takes both and keeps them in place
        editor.group(&[EntityId(51), EntityId(52)]);
        let group = editor.selection.unwrap();
        assert_eq!(editor.entity(group).unwrap().parent, Some(EntityId(50)));
        assert_eq!(editor.entity(EntityId(51)).unwrap().parent, Some(group));
        editor.undo();
        assert_eq!(editor.map().def.entities, before);

        editor.undo();
        let light = editor.entity(EntityId(52)).unwrap();
        assert_eq!(light.parent, None);
        assert_eq!(light.transform.translation, Vec3::new(12.0, 4.0, 0.0));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn pillar() -> EntityDef {
        let mut entity = EntityDef::new(EntityId(7), "pillar");
        entity.transform.translation.x = 3.0;
        entity
    }

    #[test]
    fn a_deleted_table_and_map_come_back_with_undo() {
        let root = std::env::temp_dir().join(format!("mge_editor_trash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let index = editor.project.add_table("loot").unwrap();
        let path = editor.project.tables[index].path.clone();
        editor.project.save().unwrap();
        editor.delete_doomed(Doomed::Table(index));
        assert!(!root.join(path.as_str()).exists());
        editor.undo();
        assert!(root.join(path.as_str()).exists());
        assert!(editor.project.tables.iter().any(|doc| doc.path == path));
        editor.redo();
        assert!(!root.join(path.as_str()).exists());
        editor.undo();
        assert!(root.join(path.as_str()).exists());

        editor.project.add_map(MapKind::D3);
        editor.project.save().unwrap();
        let maps = editor.project.maps.len();
        editor.active_map = maps - 1;
        let name = editor.project.maps[maps - 1].name.clone();
        editor.delete_map();
        assert_eq!(editor.project.maps.len(), maps - 1);
        editor.undo();
        assert_eq!(editor.project.maps.len(), maps);
        assert_eq!(editor.project.maps[maps - 1].name, name);
        assert!(editor.project.root.join(".mge/trash/.gitignore").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn steps_of_a_table_are_in_the_timeline() {
        let root = std::env::temp_dir().join(format!("mge_editor_timeline_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let index = editor.project.add_table("loot").unwrap();
        let start = editor.project.world.default_map.clone();
        let doc = &mut editor.project.tables[index];
        doc.checkpoint(false);
        doc.def.row_type = "changed".into();
        doc.touch();
        editor.set_default_map(Some("elsewhere".into()));
        let (done, _) = editor.timeline();
        let labels: Vec<_> = done.iter().map(|step| step.label.as_str()).collect();
        assert_eq!(labels, ["Change table loot", "Start with map elsewhere"]);
        // one step back takes the newer one
        editor.step_to(Some(done[0].stamp));
        assert_eq!(editor.project.tables[index].def.row_type, "changed");
        assert_eq!(editor.project.world.default_map, start);
        editor.step_to(None);
        assert_eq!(editor.project.tables[index].def.row_type, "");
        let (done, undone) = editor.timeline();
        assert!(done.is_empty());
        assert_eq!(undone.len(), 2);
        editor.step_to(Some(undone[1].stamp));
        assert_eq!(editor.project.tables[index].def.row_type, "changed");
        assert_eq!(
            editor.project.world.default_map.as_deref(),
            Some("elsewhere")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_dropped_group_takes_back_tables_and_deletes() {
        let root = std::env::temp_dir().join(format!("mge_editor_drop_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let index = editor.project.add_table("loot").unwrap();
        let other = editor.project.add_table("gone").unwrap();
        let gone = editor.project.tables[other].path.clone();
        editor.project.save().unwrap();
        editor.begin_group();
        let doc = &mut editor.project.tables[index];
        doc.checkpoint(false);
        doc.def.row_type = "changed".into();
        editor.delete_doomed(Doomed::Table(other));
        assert!(!root.join(gone.as_str()).exists());
        editor.drop_group();
        assert!(
            editor
                .project
                .tables
                .iter()
                .all(|doc| doc.def.row_type.is_empty())
        );
        assert!(root.join(gone.as_str()).exists());
        assert!(editor.timeline().0.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_import_is_a_step_of_undo() {
        let root = std::env::temp_dir().join(format!("mge_editor_import_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let file = root.join("assets/in/brick.png");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();
        editor.project.scan_assets();
        editor.record_import(vec!["assets/in/brick.png".into()]);
        editor.undo();
        assert!(!file.exists());
        editor.redo();
        assert!(file.exists());
        editor.undo();
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn renames_are_steps_of_undo() {
        let root = std::env::temp_dir().join(format!("mge_editor_rename_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let index = editor.project.add_table("loot").unwrap();
        editor.project.save().unwrap();
        let file = root.join("assets/notes.txt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();
        editor.project.scan_assets();
        let rename = |editor: &mut Editor, target: RenameTarget, text: &str| {
            editor.rename = Some(Rename {
                target,
                text: text.to_owned(),
                fresh: false,
            });
            editor.finish_rename(true);
        };
        rename(&mut editor, RenameTarget::Table(index), "prices");
        rename(
            &mut editor,
            RenameTarget::File("assets/notes.txt".into()),
            "todo",
        );
        assert!(root.join("assets/todo.txt").exists());
        let names = |editor: &Editor| -> Vec<String> {
            editor
                .project
                .tables
                .iter()
                .map(|doc| doc.name.clone())
                .collect()
        };
        assert!(names(&editor).contains(&"prices".to_owned()));
        editor.undo();
        assert!(file.exists() && !root.join("assets/todo.txt").exists());
        editor.undo();
        assert!(names(&editor).contains(&"loot".to_owned()));
        assert!(!names(&editor).contains(&"prices".to_owned()));
        editor.redo();
        editor.redo();
        assert!(names(&editor).contains(&"prices".to_owned()));
        assert!(root.join("assets/todo.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_renamed_bus_takes_its_cues_back_along() {
        let root = std::env::temp_dir().join(format!("mge_editor_bus_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let bus = editor.project.add_bus();
        let name = editor.project.world.audio.buses[bus].name.clone();
        let cue = editor.project.add_cue("step", Vec::new()).unwrap();
        editor.project.cues[cue].def.bus = mge_format::AudioBus::Named(name.clone());
        let mark = crate::history::next_stamp();
        let before = editor.project.world.clone();
        editor.project.rename_bus(bus, "steps").unwrap();
        editor.record_world_since(before, mark);
        let named = |editor: &Editor| editor.project.cues[cue].def.bus.clone();
        assert_eq!(named(&editor), mge_format::AudioBus::Named("steps".into()));
        assert_eq!(editor.timeline().0.len(), 1);
        editor.undo();
        assert_eq!(editor.project.world.audio.buses[bus].name, name);
        assert_eq!(named(&editor), mge_format::AudioBus::Named(name));
        editor.redo();
        assert_eq!(named(&editor), mge_format::AudioBus::Named("steps".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn world_settings_are_steps_of_undo() {
        let root = std::env::temp_dir().join(format!("mge_editor_world_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let before = editor.project.world.clone();
        editor.project.world.languages.push("fr".into());
        editor.record_world(before.clone());
        editor.project.add_map(MapKind::D3);
        let maps = editor.project.world.maps.clone();
        editor.undo();
        assert_eq!(editor.project.world.languages, before.languages);
        // the lists of documents are not settings
        assert_eq!(editor.project.world.maps, maps);
        editor.redo();
        assert!(
            editor
                .project
                .world
                .languages
                .iter()
                .any(|code| code == "fr")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn several_entities_change_in_one_step() {
        let root = std::env::temp_dir().join(format!("mge_editor_many_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let mut a = pillar();
        a.id = EntityId(30);
        let mut b = pillar();
        b.id = EntityId(31);
        b.transform.translation.x = 9.0;
        editor.apply(Edit::Add(vec![a.clone(), b.clone()]), false);
        let before = crate::multi::shared(&a, &[&b]);
        let mut after = before.clone();
        after.transform.scale = Vec3::splat(2.0);
        let afters = [&a, &b]
            .iter()
            .filter_map(|target| crate::multi::spread(&before, &after, target))
            .collect();
        editor.set_entities(afters, true);
        // the drag of a field goes on in the same step
        after.transform.scale = Vec3::splat(3.0);
        let afters = [30, 31]
            .iter()
            .filter_map(|id| editor.entity(EntityId(*id)))
            .filter_map(|target| crate::multi::spread(&before, &after, target))
            .collect();
        editor.set_entities(afters, true);
        let x = |editor: &Editor, id| editor.entity(EntityId(id)).unwrap().transform;
        assert_eq!(x(&editor, 31).scale, Vec3::splat(3.0));
        assert_eq!(x(&editor, 31).translation.x, 9.0);
        editor.undo();
        assert_eq!(x(&editor, 30).scale, a.transform.scale);
        assert_eq!(x(&editor, 31).scale, b.transform.scale);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn make_prefab_leaves_an_instance_and_can_be_undone() {
        let root = std::env::temp_dir().join(format!("mge_editor_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        // a new map starts with its own entities
        let base = editor.map().def.entities.len();
        editor.apply(Edit::Add(vec![pillar()]), false);
        let mut child = EntityDef::new(EntityId(8), "top");
        child.parent = Some(EntityId(7));
        editor.apply(Edit::Add(vec![child]), false);

        editor.make_prefab(EntityId(7));
        let entities = &editor.map().def.entities;
        assert_eq!(entities.len(), base + 1);
        let instance = entities.last().unwrap();
        assert_eq!(instance.id, EntityId(7));
        assert_eq!(instance.transform.translation.x, 3.0);
        assert!(matches!(
            instance.components[..],
            [ComponentDef::PrefabInstance(_)]
        ));
        let prefab = &editor.project.prefabs[0];
        assert_eq!(prefab.def.entities.len(), 2);
        assert_eq!(prefab.def.entities[0].transform.translation.x, 0.0);
        assert!(root.join(prefab.path.as_str()).exists());

        // editing the prefab works on its entities, leaving returns to the map
        editor.open_prefab(0);
        assert_eq!(editor.map().def.entities.len(), 2);
        editor.switch_map(0);
        assert_eq!(editor.map().def.entities.len(), base + 1);

        editor.undo();
        assert_eq!(editor.map().def.entities.len(), base + 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn painting_tiles_patches_the_layer_and_can_be_undone() {
        let root = std::env::temp_dir().join(format!("mge_editor_tiles_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let layer = TilemapLayerDef {
            tileset: AssetRef::new("assets/tiles.png"),
            tile_size: UVec2::splat(16),
            world_tile_size: Vec2::ONE,
            chunk_size: 32,
            chunks: Vec::new(),
            autotiles: Vec::new(),
        };
        let id = editor.add_entity("tiles", None, vec![ComponentDef::TilemapLayer(layer)]);
        editor.select(Some(id));
        editor.sync = Sync::None;

        editor.ink_tiles(&[IVec2::new(-1, 40)], TileInk::Tile(3), true);
        assert_eq!(editor.sync, Sync::Tiles);
        assert_eq!(editor.selected_layer().unwrap().tile(IVec2::new(-1, 40)), 3);

        // painting the same tile again changes nothing
        editor.sync = Sync::None;
        editor.ink_tiles(&[IVec2::new(-1, 40)], TileInk::Tile(3), true);
        assert_eq!(editor.sync, Sync::None);

        editor.undo();
        assert!(editor.selected_layer().unwrap().chunks.is_empty());

        // a rectangle of autotiles is one step of undo
        let mut entity = editor.entity(id).unwrap().clone();
        if let ComponentDef::TilemapLayer(layer) = &mut entity.components[0] {
            layer
                .autotiles
                .push(mge_format::AutotileDef::from_first("ground", 100));
        }
        editor.set_entity(entity, false);
        let cells = mge_format::rectangle(IVec2::ZERO, IVec2::new(2, 1));
        editor.ink_tiles(&cells, TileInk::Autotile(0), false);
        assert_eq!(
            editor.selected_layer().unwrap().tile(IVec2::X),
            100 + 1 + 2 + 8
        );
        editor.undo();
        assert!(editor.selected_layer().unwrap().chunks.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn terrain_is_edited_undone_saved_and_exported() {
        use mge_runtime::terrain::{Brush, BrushEdit, Rng, brush::apply};

        let (root, mut editor) = scratch("terrain");
        editor.create_terrain(TerrainDef::default());
        assert_eq!(editor.field().coords().len(), 4);
        assert_eq!(editor.terrain().unwrap().tiles.len(), 4);
        assert!(std::mem::take(&mut editor.terrain_changed));
        assert_eq!(
            editor.sync,
            Sync::Rebuild,
            "nothing but the first sync is pending"
        );

        // a stroke across the border creates the tile it reaches into
        editor.begin_stroke();
        let brush = Brush::default();
        let center = Vec2::new(64.0, 10.0);
        editor.field_mut().ensure_under(center, brush.radius);
        let raise = BrushEdit::Raise { direction: 1.0 };
        apply(editor.field_mut(), raise, brush, center, 0.5, &mut Rng(1));
        editor.end_stroke();
        assert_eq!(editor.field().coords().len(), 5);
        assert!(editor.field().height_at(center).unwrap() > 1.0);
        assert_eq!(editor.terrain().unwrap().tiles.len(), 5);

        editor.undo();
        assert_eq!(editor.field().coords().len(), 4);
        assert_eq!(editor.field().height_at(Vec2::new(60.0, 10.0)), Some(0.0));
        editor.redo();
        let height = editor.field().height_at(center).unwrap();

        editor.save();
        assert!(!editor.project.is_dirty());
        assert!(root.join("terrain/map_1.1_0.tile.bin").is_file());
        let reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.maps[0].field.height_at(center), Some(height));

        // renaming moves the tiles along
        editor.rename_map("island");
        assert!(root.join("terrain/island.1_0.tile.bin").is_file());
        assert!(!root.join("terrain/map_1.1_0.tile.bin").exists());
        let reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.maps[0].field.coords().len(), 5);

        let target = root.join("out");
        let report = crate::export::export(&editor.project, &target).unwrap();
        assert!(report.missing.is_empty());
        assert!(target.join("terrain/island.1_0.tile.bin").is_file());

        // removing the terrain removes its files with the next save
        editor.remove_terrain();
        assert!(editor.terrain().is_none() && editor.field().is_empty());
        editor.save();
        assert!(!root.join("terrain/island.1_0.tile.bin").exists());
        editor.undo();
        assert_eq!(editor.field().coords().len(), 5);
        assert_eq!(editor.field().height_at(center), Some(height));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_click_on_a_map_beside_opens_it_and_keeps_the_other_beside() {
        let root = std::env::temp_dir().join(format!("mge_editor_beside_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let first = editor.active_map;
        let kind = editor.map().def.kind;
        let second = editor.project.add_map(kind);
        editor.switch_map(second);
        let tree = editor.add_entity("tree", None, Vec::new());
        editor.switch_map(first);
        editor.shown_maps.insert(second);
        assert_eq!(editor.maps_beside(), [second]);

        editor.open_beside(second, tree);
        assert_eq!(editor.active_map, second);
        assert_eq!(editor.selection, Some(tree));
        assert_eq!(editor.maps_beside(), [first]);

        // a map of another kind is never beside, a click cannot open it
        let flat = editor.project.add_map(MapKind::D2);
        editor.open_beside(flat, tree);
        assert_eq!(editor.active_map, second);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn maps_can_be_renamed_and_deleted() {
        let root = std::env::temp_dir().join(format!("mge_editor_maps_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let first = editor.map().name.clone();
        let index = editor.project.add_map(MapKind::D2);
        editor.switch_map(index);
        editor.save();
        let old_file = root.join(editor.map().path.as_str());
        assert!(old_file.exists());

        editor.rename_map("cave");
        assert!(!old_file.exists());
        assert!(root.join("maps/cave.map.ron").exists());
        editor.rename_map(&first);
        assert_eq!(editor.map().name, "cave", "taken names are refused");

        // the renamed map is found again after reopening the project
        let reopened = Project::open(&root).unwrap();
        assert!(reopened.maps.iter().any(|map| map.name == "cave"));

        editor.delete_map();
        assert_eq!(editor.map().name, first);
        assert!(!root.join("maps/cave.map.ron").exists());
        editor.delete_map();
        assert_eq!(editor.project.maps.len(), 1, "the last map stays");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_hole_click_can_be_undone_and_redone() {
        use mge_runtime::terrain::{Brush, BrushEdit, Rng, brush::apply};

        let (root, mut editor) = scratch("hole");
        editor.create_terrain(TerrainDef::default());
        let center = Vec2::new(10.0, 10.0);
        // a click is a stroke with a single step
        editor.begin_stroke();
        let open = BrushEdit::Hole { open: true };
        apply(
            editor.field_mut(),
            open,
            Brush::default(),
            center,
            0.016,
            &mut Rng(1),
        );
        editor.end_stroke();
        assert!(editor.field().is_hole_at(center));
        assert!(editor.can_undo());

        editor.terrain_changed = false;
        editor.undo();
        assert!(!editor.field().is_hole_at(center));
        assert!(editor.terrain_changed, "the preview is told to rebuild");
        assert!(
            editor.terrain().is_some(),
            "creating the terrain is its own step"
        );
        editor.redo();
        assert!(editor.field().is_hole_at(center));

        // an unfinished stroke is closed before stepping back
        editor.begin_stroke();
        let close = BrushEdit::Hole { open: false };
        apply(
            editor.field_mut(),
            close,
            Brush::default(),
            center,
            0.016,
            &mut Rng(1),
        );
        editor.undo();
        assert!(editor.field().is_hole_at(center));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_sea_is_edited_and_undone_without_a_rebuild() {
        use mge_format::SeaDef;

        let (root, mut editor) = scratch("sea");
        editor.sync = Sync::None;
        editor.set_sea(Some(SeaDef::default()), false);
        assert!(editor.sea_changed && editor.sync == Sync::None);
        // dragging the level is one step
        for level in [1.0, 2.0, 3.0] {
            editor.set_sea(
                Some(SeaDef {
                    level,
                    ..Default::default()
                }),
                true,
            );
        }
        assert_eq!(editor.map().def.sea.as_ref().unwrap().level, 3.0);
        editor.undo();
        assert_eq!(editor.map().def.sea, Some(SeaDef::default()));
        editor.undo();
        assert_eq!(editor.map().def.sea, None);
        editor.redo();
        assert!(editor.map().def.sea.is_some() && editor.sync == Sync::None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sky_is_edited_undone_and_saved_without_a_rebuild() {
        let (root, mut editor) = scratch("sky");
        assert!(editor.sky_allowed() && editor.sky().is_none());
        editor.sync = Sync::None;

        editor.create_sky(SkyDef::default());
        // the sun that came with the map is moved, not doubled
        let sky = editor.sky().unwrap().clone();
        assert!(matches!(sky.bodies[0].light, BodyLight::Linked { .. }));
        assert!(sky.problems(&editor.map().def).is_empty());
        assert_eq!(editor.sky_hour, sky.cycle.start_hour);
        assert!(editor.sky_changed && editor.sync == Sync::None);

        // dragging a value is one step
        for density in [0.6, 0.7, 0.8] {
            let mut after = editor.sky().unwrap().clone();
            after.stars.density = density;
            editor.set_sky(Some(after), true);
        }
        assert_eq!(editor.sky().unwrap().stars.density, 0.8);
        editor.undo();
        assert_eq!(editor.sky(), Some(&sky));
        editor.undo();
        assert!(editor.sky().is_none());
        editor.redo();
        editor.redo();
        assert_eq!(editor.sky().unwrap().stars.density, 0.8);
        assert_eq!(editor.sync, Sync::None);

        editor.save();
        let reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.maps[0].def.sky.as_ref(), editor.sky());

        editor.set_sky(None, false);
        assert!(editor.sky().is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn material_and_map_edits_are_undone_in_the_order_they_were_made() {
        let (root, mut editor) = scratch("order");
        let index = editor.project.add_material(Default::default()).unwrap();
        let before = editor.project.materials[index].def.clone();
        let mut after = before.clone();
        let MaterialDef::Standard(standard) = &mut after else {
            panic!("new materials are standard ones");
        };
        standard.metallic = 0.75;

        editor.add_entity("first", None, Vec::new());
        editor.set_material(index, after.clone());
        editor.add_entity("second", None, Vec::new());
        let default_map = editor.project.world.default_map.clone();
        editor.set_default_map(None);
        let count = |editor: &Editor| editor.map().def.entities.len();
        let entities = count(&editor);

        editor.undo();
        assert_eq!(editor.project.world.default_map, default_map);
        editor.undo();
        assert_eq!(count(&editor), entities - 1);
        assert_eq!(editor.project.materials[index].def, after);
        editor.undo();
        assert_eq!(editor.project.materials[index].def, before);
        editor.undo();
        assert_eq!(count(&editor), entities - 2);
        assert!(!editor.can_undo());

        for _ in 0..4 {
            assert!(editor.can_redo());
            editor.redo();
        }
        assert!(!editor.can_redo());
        assert_eq!(count(&editor), entities);
        assert_eq!(editor.project.materials[index].def, after);
        assert_eq!(editor.project.world.default_map, None);

        // a new edit drops the steps that were undone, in both histories
        editor.undo();
        editor.undo();
        editor.set_material(index, before.clone());
        assert!(!editor.can_redo());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn renaming_a_material_moves_its_file_and_its_uses() {
        use mge_format::References;

        let (root, mut editor) = scratch("rename_material");
        let index = editor.project.add_material(Default::default()).unwrap();
        let old = editor.project.materials[index].path.clone();
        editor.apply(Edit::Add(vec![mesh_with(&old)]), false);
        let material_of = |editor: &Editor| {
            let entity = editor.entity(EntityId(40))?;
            let Some(ComponentDef::Mesh(mesh)) = entity.components.first() else {
                return None;
            };
            mesh.material.clone()
        };

        editor.start_rename(RenameTarget::Material(index));
        editor.rename.as_mut().unwrap().text = "stone".to_owned();
        editor.finish_rename(true);

        let new = AssetRef::new("materials/stone.mat.ron");
        assert_eq!(editor.project.materials[index].name, "stone");
        assert!(!root.join(old.as_str()).exists());
        assert!(root.join(new.as_str()).exists());
        assert_eq!(material_of(&editor), Some(new.clone()));
        // the rename is a step, steps recorded before it follow it
        editor.undo();
        assert!(root.join(old.as_str()).exists());
        assert_eq!(material_of(&editor), Some(old.clone()));
        editor.undo();
        assert!(editor.entity(EntityId(40)).is_none());
        editor.redo();
        editor.redo();
        assert_eq!(material_of(&editor), Some(new.clone()));

        let reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.materials[index].name, "stone");
        assert!(reopened.maps[0].def.refs().contains(&new));

        // a taken or unusable name changes nothing
        let other = editor.project.add_material(Default::default()).unwrap();
        let other_path = editor.project.materials[other].path.clone();
        for name in ["stone", "a/b"] {
            editor.start_rename(RenameTarget::Material(other));
            editor.rename.as_mut().unwrap().text = name.to_owned();
            editor.finish_rename(true);
            assert_eq!(editor.project.materials[other].path, other_path);
            assert!(root.join(other_path.as_str()).exists());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn apply_takes_added_and_left_out_entities_into_the_prefab() {
        use mge_format::{OverridePatch, PrefabOverride};
        let (root, mut editor) = scratch("apply_added");
        let mut body = EntityDef::new(EntityId(1), "body");
        body.transform.translation.x = 0.0;
        let mut wheel = EntityDef::new(EntityId(2), "wheel");
        wheel.parent = Some(EntityId(1));
        let prefab = editor.project.add_prefab(vec![body, wheel]).unwrap();
        editor.place_prefab(prefab);
        let id = editor.selection.unwrap();
        let mut entity = editor.entity(id).unwrap().clone();
        if let Some(ComponentDef::PrefabInstance(instance)) = entity.components.first_mut() {
            let mut lamp = EntityDef::new(EntityId(1 << 40), "lamp");
            lamp.parent = Some(EntityId(1));
            instance.overrides = vec![
                PrefabOverride::new(EntityId(2), OverridePatch::Removed),
                PrefabOverride::new(EntityId(1 << 40), OverridePatch::Added(Box::new(lamp))),
            ];
        }
        editor.set_entity(entity, false);
        let (_, count) = editor.apply_instance(id).unwrap();
        assert_eq!(count, 2);
        let entities = &editor.project.prefabs[prefab].def.entities;
        let names: Vec<_> = entities.iter().map(|entity| entity.name.as_str()).collect();
        assert_eq!(names, ["body", "lamp"]);
        // the added one gets an id of the prefab
        assert_eq!(entities[1].id, EntityId(3));
        assert_eq!(entities[1].parent, Some(EntityId(1)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_prefab_cannot_be_placed_inside_what_it_holds() {
        let (root, mut editor) = scratch("prefab_loop");
        let inner = editor.project.add_prefab(Vec::new()).unwrap();
        let outer = editor.project.add_prefab(Vec::new()).unwrap();
        editor.open_prefab(outer);
        editor.place_prefab(inner);
        assert_eq!(editor.map().def.entities.len(), 1);
        editor.open_prefab(inner);
        editor.place_prefab(outer);
        assert!(editor.map().def.entities.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn renaming_a_prefab_and_a_file_keeps_their_uses() {
        use mge_format::References;

        let (root, mut editor) = scratch("rename_prefab");
        std::fs::create_dir_all(root.join("assets/models")).unwrap();
        std::fs::write(root.join("assets/models/tree.glb"), b"glb").unwrap();
        editor.project.scan_assets();
        let model = editor.add_entity(
            "tree",
            None,
            vec![ComponentDef::Model(mge_format::ModelDef {
                source: AssetRef::new("assets/models/tree.glb"),
                scene: 0,
            })],
        );
        let prefab = editor.project.add_prefab(Vec::new()).unwrap();
        editor.place_prefab(prefab);

        editor.start_rename(RenameTarget::Prefab(prefab));
        editor.rename.as_mut().unwrap().text = "house".to_owned();
        editor.finish_rename(true);
        editor.start_rename(RenameTarget::File("assets/models/tree.glb".to_owned()));
        assert_eq!(editor.rename.as_ref().unwrap().text, "tree");
        editor.rename.as_mut().unwrap().text = "oak".to_owned();
        editor.finish_rename(true);

        assert!(root.join("prefabs/house.prefab.ron").exists());
        assert!(root.join("assets/models/oak.glb").exists());
        assert!(!root.join("assets/models/tree.glb").exists());
        assert!(
            editor
                .project
                .assets
                .contains(&"assets/models/oak.glb".to_owned())
        );
        let refs = editor.map().def.refs();
        assert!(refs.contains(&AssetRef::new("prefabs/house.prefab.ron")));
        assert!(refs.contains(&AssetRef::new("assets/models/oak.glb")));
        assert_eq!(refs.len(), 2);

        // an entity name is an ordinary undo step
        editor.start_rename(RenameTarget::Entity(model));
        editor.rename.as_mut().unwrap().text = "old oak".to_owned();
        editor.finish_rename(true);
        assert_eq!(editor.entity(model).unwrap().name, "old oak");
        editor.undo();
        assert_eq!(editor.entity(model).unwrap().name, "tree");

        let reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.prefabs[0].name, "house");
        assert_eq!(reopened.maps[0].def.refs().len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn scratch(name: &str) -> (std::path::PathBuf, Editor) {
        let root = std::env::temp_dir().join(format!("mge_editor_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let editor = Editor::new(Project::open(&root).unwrap());
        (root, editor)
    }

    #[test]
    fn navigation_settings_can_be_undone() {
        let (root, mut editor) = scratch("nav_undo");
        let before = editor.map().def.nav.clone();
        let entities = editor.map().def.entities.clone();
        let mut after = before.clone();
        after.enabled = true;
        after.agent_radius = 0.7;
        after.mesh = Some(AssetRef::new("maps/main.nav"));
        after.baked_from = 12;
        editor.set_nav(after.clone());
        assert_eq!(editor.map().def.nav, after);
        assert!(editor.map().dirty);
        editor.undo();
        assert_eq!(editor.map().def.nav, before);
        editor.redo();
        assert_eq!(editor.map().def.nav, after);
        assert_eq!(editor.map().def.entities, entities);
        // the same again is no step
        editor.set_nav(after);
        editor.undo();
        assert_eq!(editor.map().def.nav, before);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn mesh_with(material: &AssetRef) -> EntityDef {
        let mut entity = EntityDef::new(EntityId(40), "box");
        entity
            .components
            .push(ComponentDef::Mesh(mge_format::MeshDef {
                shape: mge_format::MeshShape::Cuboid {
                    size: bevy::math::Vec3::ONE,
                },
                material: Some(material.clone()),
                cast_shadows: true,
            }));
        entity
    }

    #[test]
    fn deleting_a_material_removes_its_file_and_its_uses() {
        let (root, mut editor) = scratch("material");
        let keep = editor.project.add_material(Default::default()).unwrap();
        let gone = editor.project.add_material(Default::default()).unwrap();
        let path = editor.project.materials[gone].path.clone();
        let kept = editor.project.materials[keep].name.clone();
        editor.apply(Edit::Add(vec![mesh_with(&path)]), false);
        editor.selected_material = Some(gone);

        editor.delete_doomed(Doomed::Material(gone));
        assert_eq!(editor.project.materials.len(), 1);
        assert_eq!(editor.project.materials[0].name, kept);
        assert_eq!(editor.project.world.materials.len(), 1);
        assert!(!root.join(path.as_str()).exists());
        assert_eq!(editor.selected_material, None);
        let Some(ComponentDef::Mesh(mesh)) =
            editor.entity(EntityId(40)).unwrap().components.first()
        else {
            panic!("the mesh is gone");
        };
        assert_eq!(mesh.material, None);
        // the manifest on disk no longer lists it
        let reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.materials.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_placed_prefab_and_a_used_file_are_kept() {
        let (root, mut editor) = scratch("used");
        editor.apply(Edit::Add(vec![pillar()]), false);
        editor.make_prefab(EntityId(7));
        editor.delete_doomed(Doomed::Prefab(0));
        assert_eq!(editor.project.prefabs.len(), 1, "{}", editor.status);
        assert!(
            editor.status.contains("could not delete"),
            "{}",
            editor.status
        );

        let file = "assets/shader.wesl".to_owned();
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join(&file), "").unwrap();
        editor.project.scan_assets();
        let material = editor.project.add_material(Default::default()).unwrap();
        let mut entity = mesh_with(&editor.project.materials[material].path.clone());
        entity.id = EntityId(41);
        entity.properties.insert(
            "file".into(),
            mge_format::PropertyValue::String(file.clone()),
        );
        editor.apply(Edit::Add(vec![entity]), false);
        editor.delete_doomed(Doomed::File(file.clone()));
        assert!(root.join(&file).exists(), "{}", editor.status);

        editor.delete(EntityId(41));
        editor.delete_doomed(Doomed::File(file.clone()));
        assert!(!root.join(&file).exists(), "{}", editor.status);
        assert!(!editor.project.assets.contains(&file));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn paste_adds_a_copy_with_new_ids() {
        let (root, mut editor) = scratch("paste");
        editor.apply(Edit::Add(vec![pillar()]), false);
        let mut child = EntityDef::new(EntityId(8), "top");
        child.parent = Some(EntityId(7));
        editor.apply(Edit::Add(vec![child]), false);
        let before = editor.map().def.entities.len();

        editor.copy(EntityId(7));
        editor.paste();
        let entities = &editor.map().def.entities;
        assert_eq!(entities.len(), before + 2);
        let root_copy = &entities[before];
        assert_ne!(root_copy.id, EntityId(7));
        assert_ne!(root_copy.name, "pillar");
        assert_eq!(entities[before + 1].parent, Some(root_copy.id));
        assert_eq!(editor.selection, Some(root_copy.id));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn errors_are_kept_as_messages() {
        let (root, mut editor) = scratch("messages");
        editor.status = "could not write the map".into();
        editor.collect_status();
        editor.status = "saved".into();
        editor.collect_status();
        assert!(editor.status.is_empty());
        assert_eq!(editor.messages.len(), 2);
        assert!(editor.messages[0].error && !editor.messages[1].error);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Short notice over the viewport about a changed setting.
#[derive(Debug, Clone, PartialEq)]
pub struct Hud {
    pub label: &'static str,
    pub value: String,
    /// Position of the value in its range, from 0 to 1.
    pub fraction: f32,
    /// Counts up with every change to restart the timer.
    pub serial: u32,
}

impl Editor {
    pub fn show_hud(&mut self, label: &'static str, value: String, fraction: f32) {
        let serial = self
            .hud
            .as_ref()
            .map_or(0, |hud| hud.serial.wrapping_add(1));
        self.hud = Some(Hud {
            label,
            value,
            fraction: fraction.clamp(0.0, 1.0),
            serial,
        });
    }
}

/// What the settings window shows.
#[derive(Default)]
pub struct SettingsView {
    pub query: String,
    /// Index of the category in the sidebar, None shows all.
    pub category: Option<usize>,
    pub focus_search: bool,
    /// Reset all waits for its confirmation.
    pub confirm_reset: bool,
}
