//! Undo steps that branch: a change made after going back starts a new branch
//! and the steps that were taken back stay reachable.

use std::time::Instant;

use crate::history::COALESCE_WINDOW;

/// Steps a tree keeps, the oldest leaves of other branches go first.
const LIMIT: usize = 256;

pub struct Step<T> {
    pub state: T,
    pub label: String,
    pub parent: Option<usize>,
    /// The child redo goes to, the one that was left last.
    next: Option<usize>,
}

pub struct UndoTree<T> {
    steps: Vec<Step<T>>,
    current: usize,
    edited: Option<Instant>,
}

impl<T: Clone + PartialEq> UndoTree<T> {
    pub fn new(state: T, label: &str) -> Self {
        let root = Step {
            state,
            label: label.to_owned(),
            parent: None,
            next: None,
        };
        Self {
            steps: vec![root],
            current: 0,
            edited: None,
        }
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn step(&self, index: usize) -> &Step<T> {
        &self.steps[index]
    }

    /// Remembers the state after a change as a step below the current one. Changes of
    /// the same kind in quick succession form one step when `coalesce` is set.
    pub fn record(&mut self, state: T, label: &str, coalesce: bool) {
        if self.steps[self.current].state == state {
            return;
        }
        let now = Instant::now();
        let recent = self
            .edited
            .is_some_and(|edited| now.duration_since(edited) < COALESCE_WINDOW);
        self.edited = Some(now);
        let tip = &mut self.steps[self.current];
        if coalesce && recent && tip.parent.is_some() && tip.next.is_none() && tip.label == label {
            tip.state = state;
            return;
        }
        self.steps.push(Step {
            state,
            label: label.to_owned(),
            parent: Some(self.current),
            next: None,
        });
        let new = self.steps.len() - 1;
        self.steps[self.current].next = Some(new);
        self.current = new;
        self.trim();
    }

    pub fn can_undo(&self) -> bool {
        self.steps[self.current].parent.is_some()
    }

    pub fn can_redo(&self) -> bool {
        self.steps[self.current].next.is_some()
    }

    pub fn undo(&mut self) -> Option<&T> {
        let parent = self.steps[self.current].parent?;
        // redo comes back the way undo went
        self.steps[parent].next = Some(self.current);
        self.go(parent)
    }

    pub fn redo(&mut self) -> Option<&T> {
        self.go(self.steps[self.current].next?)
    }

    /// Goes to any step, redo then leads back down its branch.
    pub fn jump(&mut self, index: usize) -> Option<&T> {
        if index >= self.steps.len() {
            return None;
        }
        let mut child = index;
        while let Some(parent) = self.steps[child].parent {
            self.steps[parent].next = Some(child);
            child = parent;
        }
        self.go(index)
    }

    fn go(&mut self, index: usize) -> Option<&T> {
        self.current = index;
        self.edited = None;
        Some(&self.steps[index].state)
    }

    /// The steps as rows of a list: index and how deep its branch lies. A step
    /// keeps the depth of its parent when it is its only child.
    pub fn rows(&self) -> Vec<(usize, usize)> {
        let mut children = vec![Vec::new(); self.steps.len()];
        for (index, step) in self.steps.iter().enumerate() {
            if let Some(parent) = step.parent {
                children[parent].push(index);
            }
        }
        let mut rows = Vec::with_capacity(self.steps.len());
        let mut open = vec![(0, 0)];
        while let Some((index, depth)) = open.pop() {
            rows.push((index, depth));
            let below = &children[index];
            // the newest branch goes on straight below, the older ones are set in
            for (at, child) in below.iter().enumerate() {
                let side = at + 1 < below.len();
                open.push((*child, depth + usize::from(side)));
            }
        }
        rows
    }

    /// Drops the oldest leaf that the current step does not lie below.
    fn trim(&mut self) {
        while self.steps.len() > LIMIT {
            let mut kept = vec![false; self.steps.len()];
            let mut at = Some(self.current);
            while let Some(index) = at {
                kept[index] = true;
                at = self.steps[index].parent;
            }
            let leaf = (0..self.steps.len()).find(|index| {
                !kept[*index] && self.steps.iter().all(|step| step.parent != Some(*index))
            });
            let Some(leaf) = leaf else {
                // one long line: the root gives way to its only child
                self.drop_root();
                continue;
            };
            self.remove(leaf);
        }
    }

    fn drop_root(&mut self) {
        let child = self.steps[0].next.unwrap_or(1);
        // the other children of the root go with it, they are off the current line
        let mut gone: Vec<usize> = (1..self.steps.len())
            .filter(|index| *index != child && self.below(*index, 0) && !self.below(*index, child))
            .collect();
        gone.push(0);
        gone.sort_unstable_by(|a, b| b.cmp(a));
        self.steps[child].parent = None;
        for index in gone {
            self.remove(index);
        }
    }

    fn below(&self, mut index: usize, top: usize) -> bool {
        while let Some(parent) = self.steps[index].parent {
            if parent == top {
                return true;
            }
            index = parent;
        }
        false
    }

    fn remove(&mut self, gone: usize) {
        self.steps.remove(gone);
        let moved = |index: usize| if index > gone { index - 1 } else { index };
        for step in &mut self.steps {
            step.parent = step.parent.filter(|parent| *parent != gone).map(moved);
            step.next = step.next.filter(|next| *next != gone).map(moved);
        }
        self.current = moved(self.current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_after_undo_keeps_what_was_taken_back() {
        let mut tree = UndoTree::new(0, "opened");
        tree.record(1, "a", false);
        tree.record(2, "b", false);
        assert_eq!(tree.undo(), Some(&1));
        tree.record(3, "c", false);
        // the step that was taken back is still there, on a branch of its own
        assert_eq!(tree.len(), 4);
        assert!(!tree.can_redo());
        assert_eq!(tree.undo(), Some(&1));
        // redo goes back the way undo came
        assert_eq!(tree.redo(), Some(&3));
        assert_eq!(tree.jump(2), Some(&2));
        assert_eq!(tree.undo(), Some(&1));
        assert_eq!(tree.redo(), Some(&2));
        assert_eq!(tree.undo(), Some(&1));
        assert_eq!(tree.undo(), Some(&0));
        assert_eq!(tree.undo(), None);
        let rows = tree.rows();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0], (0, 0));
        assert_eq!(rows[1], (1, 0));
    }

    #[test]
    fn nothing_is_recorded_without_a_change_and_quick_ones_join() {
        let mut tree = UndoTree::new(0, "opened");
        tree.record(0, "a", false);
        assert_eq!(tree.len(), 1);
        tree.record(1, "drag", true);
        tree.record(2, "drag", true);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.undo(), Some(&0));
        tree.record(5, "other", true);
        assert_eq!(tree.len(), 3);
    }

    #[test]
    fn an_old_tree_loses_its_oldest_side_branches_first() {
        let mut tree = UndoTree::new(0, "opened");
        tree.record(1, "side", false);
        tree.undo();
        for value in 2..LIMIT as i32 + 40 {
            tree.record(value, "step", false);
        }
        assert_eq!(tree.len(), LIMIT);
        assert_eq!(tree.step(tree.current()).state, LIMIT as i32 + 39);
        assert!((0..tree.len()).all(|index| tree.step(index).label != "side"));
        // the line up from the current step is whole
        let mut count = 1;
        let mut at = tree.current();
        while let Some(parent) = tree.step(at).parent {
            at = parent;
            count += 1;
        }
        assert_eq!(count, LIMIT);
    }
}
