//! Walks the asset references of a document, used to collect or rewrite them.

use crate::{
    AnimClipDef, AnimatorDef, AssetRef, ColliderAssetDef, ColliderShape, ComponentDef, CueDef,
    EntityDef, LodAssetDef, LodMeshesDef, LodSource, MapDef, MaterialDef, MeshShape, OverridePatch,
    PrefabDef, PrefabOverride, PropertyValue, StandardMaterialDef, TableDef, TerrainDef,
    TerrainTile, UiDef, UiFill, UiLookDef, UiStateLook, UiWidgetDef, WorldDef,
};

/// Suffixes of the document files, text and binary.
pub const DOCUMENT_KINDS: [&str; 18] = [
    "world", "map", "prefab", "mat", "tile", "collider", "lod", "lodmesh", "anim", "animator",
    "rig", "table", "ui", "cue", "vfx", "text", "sheet", "behavior",
];

pub trait References: Clone {
    /// Calls `visit` for every reference, in a stable order.
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef));

    fn refs(&self) -> Vec<AssetRef> {
        let mut refs = Vec::new();
        self.clone()
            .visit_refs(&mut |reference| refs.push(reference.clone()));
        refs
    }
}

impl AssetRef {
    /// Whether this points at a document of the format rather than a raw file.
    pub fn is_document(&self) -> bool {
        self.document_stem().is_some()
    }

    /// Path of the binary variant of a document, other references stay as they are.
    pub fn to_binary(&self) -> AssetRef {
        match self.document_stem() {
            Some(stem) => AssetRef(format!("{stem}.bin")),
            None => self.clone(),
        }
    }

    /// The kind of document this points at: `"table"` for `tables/a.table.ron`.
    pub fn document_kind(&self) -> Option<&'static str> {
        let stem = self.document_stem()?;
        (DOCUMENT_KINDS.iter().copied()).find(|kind| {
            stem.strip_suffix(kind)
                .is_some_and(|rest| rest.ends_with('.'))
        })
    }

    // "maps/a.map.ron" -> "maps/a.map"
    fn document_stem(&self) -> Option<&str> {
        let stem = self
            .0
            .strip_suffix(".ron")
            .or_else(|| self.0.strip_suffix(".bin"))?;
        DOCUMENT_KINDS
            .iter()
            .any(|kind| {
                stem.strip_suffix(kind)
                    .is_some_and(|rest| rest.ends_with('.'))
            })
            .then_some(stem)
    }
}

fn visit_overrides(overrides: &mut [PrefabOverride], visit: &mut dyn FnMut(&mut AssetRef)) {
    for patch in overrides {
        match &mut patch.patch {
            OverridePatch::Component(component) => component.visit_refs(visit),
            OverridePatch::Property(_, value) => visit_property(value, visit),
            OverridePatch::Added(entity) => entity.visit_refs(visit),
            OverridePatch::Transform(_) | OverridePatch::Removed => {}
        }
    }
}

fn visit_property(value: &mut PropertyValue, visit: &mut dyn FnMut(&mut AssetRef)) {
    match value {
        PropertyValue::Asset(reference) => visit(reference),
        PropertyValue::List(items) => {
            items
                .iter_mut()
                .for_each(|item| visit_property(item, visit));
        }
        PropertyValue::Struct(fields) => {
            fields
                .values_mut()
                .for_each(|field| visit_property(field, visit));
        }
        _ => {}
    }
}

impl References for ComponentDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        match self {
            ComponentDef::Model(model) => visit(&mut model.source),
            ComponentDef::Mesh(mesh) => {
                if let MeshShape::Asset { source, .. } = &mut mesh.shape {
                    visit(source);
                }
                mesh.material.iter_mut().for_each(visit);
            }
            ComponentDef::Sprite(sprite) => {
                visit(&mut sprite.image);
                sprite.material.iter_mut().for_each(&mut *visit);
                sprite.sheet.iter_mut().for_each(visit);
            }
            ComponentDef::TilemapLayer(layer) => visit(&mut layer.tileset),
            ComponentDef::Collider(collider) => {
                if let ColliderShape::ConvexHull { mesh: Some(mesh) }
                | ColliderShape::Trimesh { mesh: Some(mesh) }
                | ColliderShape::Baked { asset: mesh } = &mut collider.shape
                {
                    visit(mesh);
                }
            }
            ComponentDef::PrefabInstance(instance) => {
                visit(&mut instance.prefab);
                visit_overrides(&mut instance.overrides, visit);
            }
            ComponentDef::Lod(lod) => visit(&mut lod.asset),
            ComponentDef::Animator(animator) => visit(&mut animator.asset),
            ComponentDef::Behavior(behavior) => {
                visit(&mut behavior.asset);
                for value in behavior.values.values_mut() {
                    visit_property(value, visit);
                }
            }
            ComponentDef::Game(game) => {
                for value in game.fields.values_mut() {
                    visit_property(value, visit);
                }
            }
            ComponentDef::Light(_)
            | ComponentDef::Camera(_)
            | ComponentDef::RigidBody(_)
            | ComponentDef::DepthOfField(_)
            | ComponentDef::Marker(_)
            | ComponentDef::Interactable(_)
            | ComponentDef::Trigger(_)
            | ComponentDef::CharacterController(_)
            | ComponentDef::FollowCamera(_)
            | ComponentDef::Follow2d(_)
            | ComponentDef::NavModifier(_)
            | ComponentDef::NavObstacle(_)
            | ComponentDef::ReverbZone(_)
            | ComponentDef::Joint(_)
            | ComponentDef::Vehicle(_)
            | ComponentDef::Ragdoll(_)
            | ComponentDef::NavAgent(_)
            | ComponentDef::Perception(_)
            | ComponentDef::Path(_)
            | ComponentDef::PathFollower(_)
            | ComponentDef::AudioListener => {}
            ComponentDef::AudioSource(source) => {
                if let Some(sound) = &mut source.sound {
                    visit(sound);
                }
            }
            ComponentDef::ParticleEmitter(emitter) => {
                if let Some(effect) = &mut emitter.effect {
                    visit(effect);
                }
            }
            ComponentDef::Water(water) => water.look.normal_map.iter_mut().for_each(visit),
            ComponentDef::Decal(decal) => decal.image.iter_mut().for_each(visit),
            ComponentDef::LightVolume(volume) => volume.baked.iter_mut().for_each(visit),
            ComponentDef::SpriteAnimator(_)
            | ComponentDef::ReflectionProbe(_)
            | ComponentDef::FogVolume(_) => {}
        }
    }
}

impl References for EntityDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        for value in self.properties.values_mut() {
            visit_property(value, visit);
        }
        for component in &mut self.components {
            component.visit_refs(visit);
        }
    }
}

impl References for MapDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        for entity in &mut self.entities {
            entity.visit_refs(visit);
        }
        if let Some(terrain) = &mut self.terrain {
            terrain.visit_refs(visit);
        }
        if let Some(mesh) = &mut self.nav.mesh {
            visit(mesh);
        }
        if let Some(map) = self
            .sea
            .as_mut()
            .and_then(|sea| sea.look.normal_map.as_mut())
        {
            visit(map);
        }
        if let Some(shader) = self.sky.as_mut().and_then(|sky| sky.shader.as_mut()) {
            visit(&mut shader.shader);
            for texture in &mut shader.textures {
                visit(&mut texture.texture);
            }
        }
    }
}

impl References for TerrainDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        for layer in &mut self.layers {
            layer.material.iter_mut().for_each(&mut *visit);
        }
        for kind in &mut self.scatter {
            kind.source.iter_mut().for_each(&mut *visit);
            kind.lod.iter_mut().for_each(&mut *visit);
        }
        for cover in &mut self.cover {
            cover.source.iter_mut().for_each(&mut *visit);
        }
        for tile in &mut self.tiles {
            visit(&mut tile.path);
        }
    }
}

impl References for TerrainTile {
    fn visit_refs(&mut self, _visit: &mut dyn FnMut(&mut AssetRef)) {}
}

impl References for ColliderAssetDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        visit(&mut self.source);
    }
}

impl References for LodAssetDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        visit(&mut self.source);
        for level in &mut self.levels {
            if let LodSource::Model { source, .. } = &mut level.source {
                visit(source);
            }
        }
    }
}

impl References for AnimClipDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        self.model.iter_mut().for_each(visit);
    }
}

impl References for AnimatorDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        for clip in &mut self.clips {
            visit(&mut clip.path);
        }
    }
}

impl References for crate::BehaviorDef {
    fn visit_refs(&mut self, _visit: &mut dyn FnMut(&mut AssetRef)) {}
}

impl References for crate::RigDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        visit(&mut self.model);
    }
}

impl References for LodMeshesDef {
    fn visit_refs(&mut self, _visit: &mut dyn FnMut(&mut AssetRef)) {}
}

impl References for PrefabDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        self.base.iter_mut().for_each(&mut *visit);
        visit_overrides(&mut self.overrides, visit);
        for entity in &mut self.entities {
            entity.visit_refs(visit);
        }
    }
}

impl References for StandardMaterialDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        [
            &mut self.base_color_texture,
            &mut self.emissive_texture,
            &mut self.metallic_roughness_texture,
            &mut self.normal_map_texture,
            &mut self.occlusion_texture,
            &mut self.detail.color_texture,
            &mut self.detail.normal_texture,
        ]
        .into_iter()
        .flatten()
        .for_each(visit);
    }
}

impl References for MaterialDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        match self {
            MaterialDef::Standard(standard) => standard.visit_refs(visit),
            MaterialDef::Custom(custom) => {
                visit(&mut custom.shader);
                custom.base.visit_refs(visit);
                for texture in &mut custom.textures {
                    visit(&mut texture.texture);
                }
            }
            MaterialDef::Graph(graph) => {
                graph.base.visit_refs(visit);
                for node in &mut graph.nodes {
                    if let crate::MaterialNodeKind::Texture {
                        texture: Some(texture),
                        ..
                    } = &mut node.kind
                    {
                        visit(texture);
                    }
                }
            }
        }
    }
}

impl References for WorldDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        let lists = [
            &mut self.maps,
            &mut self.prefabs,
            &mut self.materials,
            &mut self.documents,
        ];
        for named in lists.into_iter().flatten() {
            visit(&mut named.path);
        }
        self.fallback_fonts.iter_mut().for_each(&mut *visit);
        // the keys are paths too, a renamed file keeps its settings
        let imports = std::mem::take(&mut self.imports);
        for (mut path, import) in imports {
            visit(&mut path);
            self.imports.insert(path, import);
        }
    }
}

impl References for TableDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        for cell in self.rows.iter_mut().flat_map(|row| &mut row.cells) {
            visit_property(cell, visit);
        }
    }
}

fn visit_fill(fill: &mut Option<UiFill>, visit: &mut dyn FnMut(&mut AssetRef)) {
    if let Some(UiFill::Image { image, .. }) = fill {
        visit(image);
    }
}

fn visit_state(state: &mut Option<Box<UiStateLook>>, visit: &mut dyn FnMut(&mut AssetRef)) {
    if let Some(state) = state {
        visit_fill(&mut state.background, visit);
    }
}

fn visit_look(look: &mut UiLookDef, visit: &mut dyn FnMut(&mut AssetRef)) {
    visit_fill(&mut look.background, visit);
    if let Some(font) = look.text.as_mut().and_then(|text| text.font.as_mut()) {
        visit(font);
    }
    visit_state(&mut look.hovered, visit);
    visit_state(&mut look.pressed, visit);
    visit_state(&mut look.disabled, visit);
}

impl References for crate::EffectDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        for emitter in &mut self.emitters {
            if let Some(texture) = &mut emitter.texture {
                visit(texture);
            }
        }
    }
}

impl References for CueDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        self.files.iter_mut().for_each(visit);
    }
}

impl References for crate::SpriteSheetDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        visit(&mut self.image);
    }
}

impl References for UiDef {
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        if let Some(theme) = &mut self.theme {
            visit(theme);
        }
        for style in &mut self.styles {
            visit_look(&mut style.look, visit);
        }
        for node in &mut self.nodes {
            visit_look(&mut node.look, visit);
            match &mut node.widget {
                UiWidgetDef::Image { image, sheet, .. } => {
                    visit(image);
                    if let Some(sheet) = sheet {
                        visit(sheet);
                    }
                }
                UiWidgetDef::Bar {
                    fill: UiFill::Image { image, .. },
                    ..
                } => visit(image),
                UiWidgetDef::Instance { ui } => visit(ui),
                _ => {}
            }
        }
    }
}
