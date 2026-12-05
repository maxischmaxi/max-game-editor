//! Decides what an import does before anything is copied.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use crate::project::{Project, gltf_uris};

/// Files looked at in one import, a guard against picking a huge folder.
const MAX_FILES: usize = 5000;

/// What a texture of a set is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    BaseColor,
    NormalGl,
    NormalDx,
    Roughness,
    Metallic,
    Occlusion,
    Emissive,
    Displacement,
    Opacity,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::BaseColor => "Base color",
            Role::NormalGl => "Normal (OpenGL)",
            Role::NormalDx => "Normal (DirectX)",
            Role::Roughness => "Roughness",
            Role::Metallic => "Metalness",
            Role::Occlusion => "Ambient occlusion",
            Role::Emissive => "Emissive",
            Role::Displacement => "Displacement",
            Role::Opacity => "Opacity",
        }
    }

    /// Role named by the last words of a file stem.
    fn of(words: &[String]) -> Option<(Role, usize)> {
        let last = words.last()?.as_str();
        if words.len() >= 2 {
            let pair = format!("{}{last}", words[words.len() - 2]);
            let role = match pair.as_str() {
                "norgl" | "normalgl" | "normalopengl" => Some(Role::NormalGl),
                "nordx" | "normaldx" | "normaldirectx" => Some(Role::NormalDx),
                "basecolor" => Some(Role::BaseColor),
                "ambientocclusion" => Some(Role::Occlusion),
                _ => None,
            };
            if let Some(role) = role {
                return Some((role, 2));
            }
        }
        let role = match last {
            "color" | "basecolor" | "albedo" | "diffuse" | "diff" | "col" => Role::BaseColor,
            "normalgl" | "normal" | "nor" | "nrm" | "norm" => Role::NormalGl,
            "normaldx" => Role::NormalDx,
            "roughness" | "rough" => Role::Roughness,
            "metalness" | "metallic" | "metal" => Role::Metallic,
            "ambientocclusion" | "ao" | "occlusion" => Role::Occlusion,
            "emission" | "emissive" => Role::Emissive,
            "displacement" | "height" | "disp" => Role::Displacement,
            "opacity" | "alpha" => Role::Opacity,
            _ => return None,
        };
        Some((role, 1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Texture,
    Model,
    Shader,
    /// Nothing the editor can use.
    Other,
}

/// How the file gets into the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Copy,
    /// Model with the files it refers to.
    CopyModel,
    /// Model of another format, written as glTF.
    ConvertModel,
    /// DirectX normal map turned into the OpenGL layout.
    FlipGreen,
    /// Roughness and metalness written into one texture.
    Pack,
    /// Comes along with the model that refers to it.
    WithModel,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub source: PathBuf,
    pub kind: Kind,
    pub role: Option<Role>,
    pub set: Option<usize>,
    pub step: Step,
    /// Path inside the project the file ends up at.
    pub target: String,
    /// Why it is imported like this, or why it is left out.
    pub reason: String,
    pub enabled: bool,
    /// What a motion capture file says and how it comes in.
    pub motion: Option<(crate::bvh::Look, crate::bvh::Options)>,
}

/// Textures that describe one surface.
#[derive(Clone, Debug)]
pub struct TextureSet {
    pub name: String,
    pub material: String,
    pub create_material: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub items: Vec<Item>,
    pub sets: Vec<TextureSet>,
    /// More files were found than one import looks at.
    pub truncated: bool,
}

impl Plan {
    pub fn enabled(&self) -> usize {
        self.items.iter().filter(|item| item.enabled).count()
    }

    /// Enabled texture of a set with the given role.
    pub fn texture(&self, set: usize, role: Role) -> Option<&Item> {
        self.items
            .iter()
            .find(|item| item.enabled && item.set == Some(set) && item.role == Some(role))
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_image(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "webp" | "tga" | "bmp" | "ktx2" | "hdr" | "exr"
    )
}

/// Words that say nothing about the surface, like `1K` or `PNG`.
fn is_filler(word: &str) -> bool {
    let resolution = word.len() >= 2
        && word.ends_with('k')
        && word[..word.len() - 1].chars().all(|c| c.is_ascii_digit());
    resolution || is_image(word)
}

/// Splits a file stem into its set prefix and its role.
fn split_stem(stem: &str) -> (String, Option<Role>) {
    let parts: Vec<&str> = stem
        .split(['_', '-', '.', ' '])
        .filter(|part| !part.is_empty())
        .collect();
    let mut words: Vec<String> = parts.iter().map(|part| part.to_ascii_lowercase()).collect();
    while words.last().is_some_and(|word| is_filler(word)) {
        words.pop();
    }
    let role = Role::of(&words);
    if let Some((_, used)) = role {
        words.truncate(words.len() - used);
    }
    while words.last().is_some_and(|word| is_filler(word)) {
        words.pop();
    }
    // keeps the spelling of the file name
    let prefix = parts[..words.len()].join("_");
    (prefix, role.map(|(role, _)| role))
}

fn walk(path: &Path, found: &mut Vec<PathBuf>, truncated: &mut bool) {
    if found.len() >= MAX_FILES {
        *truncated = true;
        return;
    }
    if path.is_dir() {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        let mut entries: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for entry in entries {
            let hidden = entry
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'));
            if !hidden {
                walk(&entry, found, truncated);
            }
        }
    } else if path.is_file() {
        found.push(path.to_path_buf());
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn unique(base: &str, taken: &mut HashSet<String>) -> String {
    let mut name = base.to_owned();
    let mut n = 2;
    while !taken.insert(name.to_ascii_lowercase()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// Looks at the picked files and folders and decides what happens to each file.
#[cfg(test)]
pub fn plan(picked: &[PathBuf], project: &Project) -> Plan {
    plan_with(picked, material_names(project))
}

/// The names a new material must not take, in lower case.
pub fn material_names(project: &Project) -> HashSet<String> {
    let materials = project.materials.iter();
    materials
        .map(|material| material.name.to_ascii_lowercase())
        .collect()
}

/// Like `plan`, without the project so a thread can read the folders.
pub fn plan_with(picked: &[PathBuf], mut materials: HashSet<String>) -> Plan {
    let mut plan = Plan::default();
    let mut files = Vec::new();
    for path in picked {
        walk(path, &mut files, &mut plan.truncated);
    }
    files.dedup();

    // files a text gltf refers to travel with it
    let mut model_parts: HashSet<PathBuf> = HashSet::new();
    for file in files.iter().filter(|file| extension(file) == "gltf") {
        let dir = file.parent().unwrap_or(Path::new("."));
        for uri in gltf_uris(&fs::read_to_string(file).unwrap_or_default()) {
            model_parts.insert(dir.join(uri));
        }
    }

    // textures of one folder that share a prefix form a set
    let mut groups: BTreeMap<(PathBuf, String), Vec<(usize, Role)>> = BTreeMap::new();
    let stems: Vec<(String, Option<Role>)> = files
        .iter()
        .map(|file| split_stem(&file.file_stem().unwrap_or_default().to_string_lossy()))
        .collect();
    for (index, file) in files.iter().enumerate() {
        let (prefix, role) = &stems[index];
        if let (Some(role), true, false) =
            (role, is_image(&extension(file)), model_parts.contains(file))
        {
            let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
            groups
                .entry((dir, prefix.to_ascii_lowercase()))
                .or_default()
                .push((index, *role));
        }
    }

    let mut set_of: BTreeMap<usize, (usize, Role)> = BTreeMap::new();
    let mut set_dirs: Vec<(PathBuf, String)> = Vec::new();
    let mut set_names: HashSet<String> = HashSet::new();
    for ((dir, key), members) in &groups {
        let prefix = &stems[members[0].0].0;
        let base = if prefix.is_empty() {
            "textures".to_owned()
        } else {
            prefix.clone()
        };
        let name = unique(&base, &mut set_names);
        let material = unique(&name, &mut materials);
        for (index, role) in members {
            set_of.insert(*index, (plan.sets.len(), *role));
        }
        set_dirs.push((dir.clone(), key.clone()));
        plan.sets.push(TextureSet {
            name,
            material,
            create_material: true,
        });
    }

    let mut targets: HashSet<String> = HashSet::new();
    for (index, file) in files.iter().enumerate() {
        let ext = extension(file);
        let name = file_name(file);
        let mut item = Item {
            source: file.clone(),
            kind: Kind::Other,
            role: None,
            set: None,
            step: Step::Copy,
            target: String::new(),
            reason: String::new(),
            enabled: true,
            motion: None,
        };
        if model_parts.contains(file) {
            item.kind = if is_image(&ext) {
                Kind::Texture
            } else {
                Kind::Other
            };
            item.step = Step::WithModel;
            item.reason = "Used by a model, copied next to it".to_owned();
        } else if let Some((set, role)) = set_of.get(&index).copied() {
            let set_name = &plan.sets[set].name;
            item.kind = Kind::Texture;
            item.role = Some(role);
            item.set = Some(set);
            item.target = format!("assets/textures/{set_name}/{name}");
            let has = |wanted: Role| {
                set_of
                    .values()
                    .any(|(other, role)| *other == set && *role == wanted)
            };
            match role {
                Role::BaseColor => item.reason = "Color of the surface".to_owned(),
                Role::NormalGl => {
                    item.reason = "Surface detail, in the OpenGL layout Bevy expects".to_owned();
                }
                Role::NormalDx if has(Role::NormalGl) => {
                    item.enabled = false;
                    item.reason =
                        "DirectX layout, the OpenGL variant of the set is used".to_owned();
                }
                Role::NormalDx => {
                    item.step = Step::FlipGreen;
                    item.target = format!("assets/textures/{set_name}/{set_name}_NormalGL.png");
                    item.reason =
                        "DirectX layout, converted to OpenGL by inverting the green channel"
                            .to_owned();
                }
                Role::Roughness | Role::Metallic if has(Role::Roughness) && has(Role::Metallic) => {
                    item.step = Step::Pack;
                    item.target =
                        format!("assets/textures/{set_name}/{set_name}_MetallicRoughness.png");
                    item.reason =
                        "Packed into one texture: roughness in green, metalness in blue".to_owned();
                }
                Role::Roughness => item.reason = "Read from the green channel".to_owned(),
                Role::Metallic => {
                    item.step = Step::Pack;
                    item.target =
                        format!("assets/textures/{set_name}/{set_name}_MetallicRoughness.png");
                    item.reason =
                        "Written into the blue channel Bevy reads metalness from".to_owned();
                }
                Role::Occlusion => item.reason = "Darkens creases in indirect light".to_owned(),
                Role::Emissive => item.reason = "Glowing parts of the surface".to_owned(),
                Role::Displacement => {
                    item.enabled = false;
                    item.reason = "Materials have no displacement slot yet".to_owned();
                }
                Role::Opacity => {
                    item.enabled = false;
                    item.reason =
                        "Materials read transparency from the base color alpha".to_owned();
                }
            }
        } else if is_image(&ext) {
            item.kind = Kind::Texture;
            item.target = format!("assets/textures/{name}");
            let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
            let stem = file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            // a picture named like the set, without a role
            let preview = set_dirs
                .iter()
                .any(|(set_dir, key)| *set_dir == dir && !key.is_empty() && stem == *key);
            if preview {
                item.enabled = false;
                item.reason = "Preview picture of the texture set".to_owned();
            } else {
                item.reason = "Single texture".to_owned();
            }
        } else {
            match ext.as_str() {
                "glb" | "gltf" => {
                    item.kind = Kind::Model;
                    item.step = Step::CopyModel;
                    let stem = file
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    item.target = if ext == "gltf" {
                        format!("assets/models/{stem}/{name}")
                    } else {
                        format!("assets/models/{name}")
                    };
                    item.reason = if ext == "gltf" {
                        "Model, with the files it refers to".to_owned()
                    } else {
                        "Model".to_owned()
                    };
                }
                "fbx" | "obj" => {
                    item.kind = Kind::Model;
                    item.step = Step::ConvertModel;
                    let stem = file
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    item.target = format!("assets/models/{stem}.glb");
                    item.reason = "Model and its animations, converted to glTF".to_owned();
                }
                "bvh" => {
                    item.kind = Kind::Model;
                    item.step = Step::ConvertModel;
                    let stem = file
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    item.target = format!("assets/models/{stem}.glb");
                    item.reason = "Motion capture, read as an animation".to_owned();
                    item.motion = crate::bvh::look(file)
                        .ok()
                        .map(|look| (look, crate::bvh::Options::default()));
                }
                "wesl" | "wgsl" => {
                    item.kind = Kind::Shader;
                    item.target = format!("assets/shaders/{name}");
                    item.reason = "Shader for shader materials".to_owned();
                }
                _ => {
                    item.enabled = false;
                    item.target = format!("assets/other/{name}");
                    item.reason = match ext.as_str() {
                        "tres" | "tscn" | "import" => "Godot description of the material",
                        "usdc" | "usda" | "usd" | "usdz" => "USD description of the material",
                        "mtlx" => "MaterialX description of the material",
                        "blend" | "blend1" => "Blender file",
                        "mtl" => "Read together with its OBJ file",
                        "dae" => "Model format that cannot be read, use glTF or FBX",
                        "bin" => "Binary data without a model that refers to it",
                        _ => "Unknown file type",
                    }
                    .to_owned();
                }
            }
        }

        // two sources never land on the same file, packed textures share theirs
        if item.step != Step::WithModel && item.step != Step::Pack && !item.target.is_empty() {
            let (stem, ext) = item.target.rsplit_once('.').unwrap_or((&item.target, ""));
            let (stem, ext) = (stem.to_owned(), ext.to_owned());
            let mut n = 2;
            while !targets.insert(item.target.to_ascii_lowercase()) {
                item.target = format!("{stem}_{n}.{ext}");
                n += 1;
            }
        }
        plan.items.push(item);
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_split_into_prefix_and_role() {
        let cases = [
            ("Ground110_1K-PNG_Color", "Ground110", Some(Role::BaseColor)),
            (
                "Ground110_1K-PNG_NormalDX",
                "Ground110",
                Some(Role::NormalDx),
            ),
            (
                "Ground110_1K-PNG_AmbientOcclusion",
                "Ground110",
                Some(Role::Occlusion),
            ),
            ("rock_wall_nor_gl_2k", "rock_wall", Some(Role::NormalGl)),
            ("rock_wall_diff_2k", "rock_wall", Some(Role::BaseColor)),
            ("Bricks_BaseColor", "Bricks", Some(Role::BaseColor)),
            ("Ground110", "Ground110", None),
            ("player", "player", None),
        ];
        for (stem, prefix, role) in cases {
            assert_eq!(split_stem(stem), (prefix.to_owned(), role), "{stem}");
        }
    }

    fn folder(name: &str, files: &[&str]) -> (PathBuf, Project) {
        let root = std::env::temp_dir().join(format!("mge_plan_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let source = root.join("source");
        fs::create_dir_all(source.join("nested")).unwrap();
        for file in files {
            fs::write(source.join(file), b"x").unwrap();
        }
        let project = Project::open(&root.join("project")).unwrap();
        (source, project)
    }

    fn item<'a>(plan: &'a Plan, name: &str) -> &'a Item {
        plan.items
            .iter()
            .find(|item| file_name(&item.source) == name)
            .unwrap()
    }

    #[test]
    fn a_folder_becomes_a_set_with_reasons() {
        let (source, project) = folder(
            "set",
            &[
                "Ground110.png",
                "Ground110_1K-PNG.tres",
                "Ground110_1K-PNG.usdc",
                "Ground110_1K-PNG_Color.png",
                "Ground110_1K-PNG_NormalDX.png",
                "Ground110_1K-PNG_NormalGL.png",
                "Ground110_1K-PNG_Roughness.png",
                "Ground110_1K-PNG_Displacement.png",
                "nested/stripes.wesl",
            ],
        );
        let plan = plan(&[source], &project);
        assert_eq!(plan.sets.len(), 1);
        assert_eq!(plan.sets[0].name, "Ground110");

        let color = item(&plan, "Ground110_1K-PNG_Color.png");
        assert!(color.enabled);
        assert_eq!(
            color.target,
            "assets/textures/Ground110/Ground110_1K-PNG_Color.png"
        );
        assert!(item(&plan, "Ground110_1K-PNG_NormalGL.png").enabled);
        assert!(!item(&plan, "Ground110_1K-PNG_NormalDX.png").enabled);
        assert!(!item(&plan, "Ground110_1K-PNG_Displacement.png").enabled);
        assert!(!item(&plan, "Ground110.png").enabled);
        assert!(!item(&plan, "Ground110_1K-PNG.tres").enabled);
        assert_eq!(
            item(&plan, "stripes.wesl").target,
            "assets/shaders/stripes.wesl"
        );
        assert!(plan.items.iter().all(|item| !item.reason.is_empty()));
    }

    #[test]
    fn a_lone_directx_normal_map_is_converted() {
        let (source, project) = folder("dx", &["wall_Color.png", "wall_NormalDX.png"]);
        let plan = plan(&[source], &project);
        let normal = item(&plan, "wall_NormalDX.png");
        assert!(normal.enabled);
        assert_eq!(normal.step, Step::FlipGreen);
        assert_eq!(normal.target, "assets/textures/wall/wall_NormalGL.png");
    }

    #[test]
    fn roughness_and_metalness_share_one_target() {
        let (source, project) = folder("pack", &["iron_Roughness.png", "iron_Metalness.png"]);
        let plan = plan(&[source], &project);
        let rough = item(&plan, "iron_Roughness.png");
        let metal = item(&plan, "iron_Metalness.png");
        assert_eq!(rough.step, Step::Pack);
        assert_eq!(rough.target, metal.target);
    }
}
