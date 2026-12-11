//! The workspaces of the editor and which one every project was left in.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::recent::Recent;

/// What the panels of the editor focus on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Workspace {
    #[default]
    Scene,
    Terraform,
    Collider,
    Lod,
    Animation,
    /// The tables of the game, without a viewport.
    Data,
    /// The interfaces of the game, shown the way the game shows them.
    Ui,
    /// One particle effect on an empty stage.
    Vfx,
    /// The frames and animations of one sprite sheet.
    Sprites,
    /// One behavior tree, what an entity does and when.
    Ai,
}

impl Workspace {
    pub const ALL: [Workspace; 10] = [
        Workspace::Scene,
        Workspace::Terraform,
        Workspace::Collider,
        Workspace::Lod,
        Workspace::Animation,
        Workspace::Data,
        Workspace::Ui,
        Workspace::Vfx,
        Workspace::Sprites,
        Workspace::Ai,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Workspace::Scene => "Scene",
            Workspace::Terraform => "Terraform",
            Workspace::Collider => "Collider",
            Workspace::Lod => "LOD",
            Workspace::Animation => "Animation",
            Workspace::Data => "Data",
            Workspace::Ui => "UI",
            Workspace::Vfx => "VFX",
            Workspace::Sprites => "Sprites",
            Workspace::Ai => "AI",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Workspace::Scene => "scene",
            Workspace::Terraform => "terraform",
            Workspace::Collider => "collider",
            Workspace::Lod => "lod",
            Workspace::Animation => "animation",
            Workspace::Data => "data",
            Workspace::Ui => "ui",
            Workspace::Vfx => "vfx",
            Workspace::Sprites => "sprites",
            Workspace::Ai => "ai",
        }
    }

    fn parse(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|workspace| workspace.key() == key)
    }
}

/// The workspace every project was left in, one `workspace<tab>path` per line.
#[derive(Debug, Default, PartialEq)]
pub struct Workspaces {
    entries: Vec<(PathBuf, Workspace)>,
}

impl Workspaces {
    /// Lives next to the list of recent projects.
    pub fn file() -> Option<PathBuf> {
        Recent::file().map(|file| file.with_file_name("workspaces"))
    }

    pub fn read(file: &Path) -> Self {
        let entries = fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (key, path) = line.split_once('\t')?;
                Some((PathBuf::from(path), Workspace::parse(key)?))
            })
            .collect();
        Self { entries }
    }

    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let text: String = self
            .entries
            .iter()
            .map(|(path, workspace)| format!("{}\t{}\n", workspace.key(), path.display()))
            .collect();
        crate::project::write_file(file, text.as_bytes())
    }

    pub fn get(&self, project: &Path) -> Workspace {
        self.entries
            .iter()
            .find(|(path, _)| path == project)
            .map(|(_, workspace)| *workspace)
            .unwrap_or_default()
    }

    pub fn set(&mut self, project: &Path, workspace: Workspace) {
        self.entries.retain(|(path, _)| path != project);
        self.entries.push((project.to_owned(), workspace));
    }
}

/// The workspace a project was left in.
pub fn last(project: &Path) -> Workspace {
    Workspaces::file().map_or_else(Workspace::default, |file| {
        Workspaces::read(&file).get(project)
    })
}

/// Stores the workspace of a project. Losing it is harmless, so errors are ignored.
pub fn remember(project: &Path, workspace: Workspace) {
    if let Some(file) = Workspaces::file() {
        let mut all = Workspaces::read(&file);
        all.set(project, workspace);
        let _ = all.write(&file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_project_keeps_its_own_workspace() {
        let file = std::env::temp_dir().join(format!("mge_workspaces_{}", std::process::id()));
        let mut all = Workspaces::default();
        all.set(Path::new("/worlds/a"), Workspace::Terraform);
        all.set(Path::new("/worlds/b"), Workspace::Scene);
        all.set(Path::new("/worlds/a b"), Workspace::Terraform);
        all.write(&file).unwrap();

        let mut read = Workspaces::read(&file);
        assert_eq!(read, all);
        assert_eq!(read.get(Path::new("/worlds/a")), Workspace::Terraform);
        assert_eq!(read.get(Path::new("/worlds/b")), Workspace::Scene);
        assert_eq!(read.get(Path::new("/worlds/a b")), Workspace::Terraform);
        assert_eq!(read.get(Path::new("/worlds/unknown")), Workspace::Scene);

        read.set(Path::new("/worlds/a"), Workspace::Scene);
        assert_eq!(read.get(Path::new("/worlds/a")), Workspace::Scene);
        assert_eq!(read.entries.len(), 3);
        let _ = fs::remove_file(file);
    }
}
