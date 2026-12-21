//! Workspaces: named, coloured sets of tabs. Switching workspaces swaps which
//! tab strip the sidebar shows; pages in other workspaces stay loaded (they go to
//! the background lifecycle state) rather than reloading on every switch.

use velocity_core::{AccentColor, WorkspaceId, WorkspaceMeta};
use velocity_tab_manager::TabStrip;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WorkspaceError {
    #[error("no workspace with that id")]
    NotFound,
    #[error("a workspace needs a name")]
    EmptyName,
    #[error("a workspace named {0:?} already exists")]
    DuplicateName(String),
    #[error("the last workspace cannot be deleted")]
    LastWorkspace,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub meta: WorkspaceMeta,
    pub tabs: TabStrip,
}

#[derive(Debug, Clone)]
pub struct WorkspaceSet {
    spaces: Vec<Workspace>,
    active: WorkspaceId,
}

impl Default for WorkspaceSet {
    fn default() -> Self {
        Self::from_meta(WorkspaceMeta::defaults(), None)
    }
}

impl WorkspaceSet {
    /// Build from stored metadata; an empty list gets the default workspaces.
    pub fn from_meta(metas: Vec<WorkspaceMeta>, active: Option<WorkspaceId>) -> Self {
        let metas = if metas.is_empty() {
            WorkspaceMeta::defaults()
        } else {
            metas
        };
        let spaces: Vec<Workspace> = metas
            .into_iter()
            .map(|meta| Workspace {
                meta,
                tabs: TabStrip::new(),
            })
            .collect();
        let first = spaces[0].meta.id;
        let active = active
            .filter(|id| spaces.iter().any(|w| w.meta.id == *id))
            .unwrap_or(first);
        Self { spaces, active }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Workspace> {
        self.spaces.iter()
    }

    pub fn len(&self) -> usize {
        self.spaces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spaces.is_empty()
    }

    pub fn active_id(&self) -> WorkspaceId {
        self.active
    }

    pub fn active(&self) -> &Workspace {
        self.get(self.active).unwrap_or(&self.spaces[0])
    }

    pub fn active_mut(&mut self) -> &mut Workspace {
        let id = self.active;
        let i = self
            .spaces
            .iter()
            .position(|w| w.meta.id == id)
            .unwrap_or(0);
        &mut self.spaces[i]
    }

    pub fn get(&self, id: WorkspaceId) -> Option<&Workspace> {
        self.spaces.iter().find(|w| w.meta.id == id)
    }

    pub fn get_mut(&mut self, id: WorkspaceId) -> Option<&mut Workspace> {
        self.spaces.iter_mut().find(|w| w.meta.id == id)
    }

    pub fn index_of(&self, id: WorkspaceId) -> Option<usize> {
        self.spaces.iter().position(|w| w.meta.id == id)
    }

    /// The workspace owning a tab.
    pub fn find_tab(&self, tab: velocity_core::TabId) -> Option<WorkspaceId> {
        self.spaces
            .iter()
            .find(|w| w.tabs.contains(tab))
            .map(|w| w.meta.id)
    }

    pub fn switch_to(&mut self, id: WorkspaceId) -> Result<(), WorkspaceError> {
        if self.get(id).is_none() {
            return Err(WorkspaceError::NotFound);
        }
        self.active = id;
        Ok(())
    }

    /// Switch by position, wrapping (swipe / Ctrl+Alt+Arrow).
    pub fn switch_relative(&mut self, step: isize) -> WorkspaceId {
        let n = self.spaces.len() as isize;
        let cur = self.index_of(self.active).unwrap_or(0) as isize;
        self.active = self.spaces[(cur + step).rem_euclid(n) as usize].meta.id;
        self.active
    }

    fn check_name(
        &self,
        name: &str,
        except: Option<WorkspaceId>,
    ) -> Result<String, WorkspaceError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(WorkspaceError::EmptyName);
        }
        if self
            .spaces
            .iter()
            .any(|w| Some(w.meta.id) != except && w.meta.name.eq_ignore_ascii_case(name))
        {
            return Err(WorkspaceError::DuplicateName(name.to_string()));
        }
        Ok(name.to_string())
    }

    pub fn create(
        &mut self,
        name: &str,
        icon: Option<&str>,
        accent: AccentColor,
    ) -> Result<WorkspaceId, WorkspaceError> {
        let name = self.check_name(name, None)?;
        let meta = WorkspaceMeta::new(name, icon, accent);
        let id = meta.id;
        self.spaces.push(Workspace {
            meta,
            tabs: TabStrip::new(),
        });
        Ok(id)
    }

    pub fn rename(&mut self, id: WorkspaceId, name: &str) -> Result<(), WorkspaceError> {
        let name = self.check_name(name, Some(id))?;
        self.get_mut(id).ok_or(WorkspaceError::NotFound)?.meta.name = name;
        Ok(())
    }

    pub fn customize(
        &mut self,
        id: WorkspaceId,
        icon: Option<String>,
        accent: AccentColor,
    ) -> Result<(), WorkspaceError> {
        let w = self.get_mut(id).ok_or(WorkspaceError::NotFound)?;
        w.meta.icon = icon;
        w.meta.accent = accent;
        Ok(())
    }

    /// Delete a workspace, returning its tabs so the caller can release their pages.
    pub fn delete(&mut self, id: WorkspaceId) -> Result<Workspace, WorkspaceError> {
        if self.spaces.len() == 1 {
            return Err(WorkspaceError::LastWorkspace);
        }
        let i = self.index_of(id).ok_or(WorkspaceError::NotFound)?;
        let removed = self.spaces.remove(i);
        if self.active == id {
            self.active = self.spaces[i.saturating_sub(1).min(self.spaces.len() - 1)]
                .meta
                .id;
        }
        Ok(removed)
    }

    pub fn reorder(&mut self, id: WorkspaceId, to: usize) -> Result<(), WorkspaceError> {
        let from = self.index_of(id).ok_or(WorkspaceError::NotFound)?;
        let w = self.spaces.remove(from);
        self.spaces.insert(to.min(self.spaces.len()), w);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_with_four_default_workspaces() {
        let s = WorkspaceSet::default();
        let names: Vec<_> = s.iter().map(|w| w.meta.name.as_str()).collect();
        assert_eq!(names, ["Personal", "Development", "Research", "Work"]);
        assert_eq!(s.active().meta.name, "Personal");
    }

    #[test]
    fn names_must_be_unique_and_non_empty() {
        let mut s = WorkspaceSet::default();
        assert_eq!(
            s.create("  ", None, AccentColor::violet()),
            Err(WorkspaceError::EmptyName)
        );
        assert!(matches!(
            s.create("work", None, AccentColor::violet()),
            Err(WorkspaceError::DuplicateName(_))
        ));
        let id = s
            .create("Studio", Some("🎨"), AccentColor::violet())
            .unwrap();
        assert!(
            s.rename(id, "Studio").is_ok(),
            "renaming to its own name is fine"
        );
    }

    #[test]
    fn deleting_active_workspace_activates_neighbour() {
        let mut s = WorkspaceSet::default();
        let second = s.iter().nth(1).unwrap().meta.id;
        s.switch_to(second).unwrap();
        s.delete(second).unwrap();
        assert_eq!(s.active().meta.name, "Personal");
        assert_eq!(s.len(), 3);
    }

    #[test]
    fn last_workspace_cannot_be_deleted() {
        let mut s = WorkspaceSet::from_meta(
            vec![WorkspaceMeta::new("Only", None, AccentColor::violet())],
            None,
        );
        let id = s.active_id();
        assert_eq!(s.delete(id).unwrap_err(), WorkspaceError::LastWorkspace);
    }

    #[test]
    fn tabs_are_independent_per_workspace() {
        let mut s = WorkspaceSet::default();
        let t = s.active_mut().tabs.open(velocity_core::Tab::new(None));
        let personal = s.active_id();
        s.switch_relative(1);
        assert!(s.active().tabs.is_empty());
        assert_eq!(s.find_tab(t), Some(personal));
    }

    #[test]
    fn reorder_and_wraparound_switching() {
        let mut s = WorkspaceSet::default();
        let work = s.iter().last().unwrap().meta.id;
        s.reorder(work, 0).unwrap();
        assert_eq!(s.iter().next().unwrap().meta.name, "Work");
        s.switch_to(work).unwrap();
        s.switch_relative(-1);
        assert_eq!(s.active().meta.name, "Research");
    }
}
