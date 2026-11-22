//! Unlimited undo/redo as a command stack (A1).
//!
//! Every edit to a [`Document`] is a [`Cmd`]; applying a command pushes it
//! on the undo stack and clears redo. Commands carry full before/after
//! object snapshots so `revert` is exact and cheap to reason about.

use crate::model::{Document, Object, Shape, Transform};

/// One reversible edit.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Insert an object (at the end of the list).
    Add(Object),
    /// Delete an object (snapshot kept for undo).
    Remove(Object),
    /// Replace an object by id (move, resize, restyle, text edit).
    Replace {
        /// State before.
        before: Object,
        /// State after.
        after: Object,
    },
    /// Change the output transform (crop/rotate/flip/resize).
    SetTransform {
        /// Before.
        before: Transform,
        /// After.
        after: Transform,
    },
    /// Several commands as one undo step.
    Batch(Vec<Cmd>),
}

impl Cmd {
    fn apply(&self, doc: &mut Document) {
        match self {
            Cmd::Add(o) => {
                doc.next_id = doc.next_id.max(o.id + 1);
                doc.objects.push(o.clone());
            }
            Cmd::Remove(o) => doc.objects.retain(|x| x.id != o.id),
            Cmd::Replace { after, .. } => {
                if let Some(slot) = doc.objects.iter_mut().find(|x| x.id == after.id) {
                    *slot = after.clone();
                }
            }
            Cmd::SetTransform { after, .. } => doc.transform = *after,
            Cmd::Batch(v) => v.iter().for_each(|c| c.apply(doc)),
        }
    }

    fn revert(&self, doc: &mut Document) {
        match self {
            Cmd::Add(o) => doc.objects.retain(|x| x.id != o.id),
            Cmd::Remove(o) => doc.objects.push(o.clone()),
            Cmd::Replace { before, .. } => {
                if let Some(slot) = doc.objects.iter_mut().find(|x| x.id == before.id) {
                    *slot = before.clone();
                }
            }
            Cmd::SetTransform { before, .. } => doc.transform = *before,
            Cmd::Batch(v) => v.iter().rev().for_each(|c| c.revert(doc)),
        }
    }
}

/// A document plus its undo/redo stacks.
#[derive(Debug, Clone)]
pub struct Editor {
    doc: Document,
    undo: Vec<Cmd>,
    redo: Vec<Cmd>,
    /// Bumped on every change; the GUI uses it for auto-copy debounce and
    /// "unsaved changes" tracking.
    revision: u64,
}

impl Editor {
    /// Wrap a document.
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
        }
    }

    /// Current document.
    pub fn doc(&self) -> &Document {
        &self.doc
    }

    /// Mutable access for id allocation only (does not record history).
    pub fn doc_mut_for_ids(&mut self) -> &mut Document {
        &mut self.doc
    }

    /// Change counter.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Apply and record a command.
    pub fn exec(&mut self, cmd: Cmd) {
        cmd.apply(&mut self.doc);
        self.undo.push(cmd);
        self.redo.clear();
        self.revision += 1;
    }

    /// Undo the last command. Returns `false` when nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(cmd) = self.undo.pop() else {
            return false;
        };
        cmd.revert(&mut self.doc);
        self.redo.push(cmd);
        self.revision += 1;
        true
    }

    /// Redo. Returns `false` when nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(cmd) = self.redo.pop() else {
            return false;
        };
        cmd.apply(&mut self.doc);
        self.undo.push(cmd);
        self.revision += 1;
        true
    }

    /// Merge the last `n` commands into one undo step (an eraser drag
    /// removes several objects but undoes as one).
    pub fn squash(&mut self, n: usize) {
        if n < 2 || n > self.undo.len() {
            return;
        }
        let tail = self.undo.split_off(self.undo.len() - n);
        self.undo.push(Cmd::Batch(tail));
    }

    /// Something to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Something to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Add a new object.
    pub fn add(&mut self, obj: Object) {
        self.exec(Cmd::Add(obj));
    }

    /// Replace an object (no-op when unchanged or unknown).
    pub fn replace(&mut self, after: Object) {
        let Some(before) = self.doc.get(after.id).cloned() else {
            return;
        };
        if before != after {
            self.exec(Cmd::Replace { before, after });
        }
    }

    /// Delete an object; deleting a step renumbers the remaining steps
    /// (A6) inside the same undo step.
    pub fn remove(&mut self, id: u64) {
        let Some(obj) = self.doc.get(id).cloned() else {
            return;
        };
        let removed_n = match obj.shape {
            Shape::Step { n, .. } => Some(n),
            _ => None,
        };
        let mut cmds = vec![Cmd::Remove(obj)];
        if let Some(gone) = removed_n {
            for o in &self.doc.objects {
                if let Shape::Step { n, .. } = o.shape
                    && n > gone
                {
                    let mut after = o.clone();
                    if let Shape::Step { n: an, .. } = &mut after.shape {
                        *an = n - 1;
                    }
                    cmds.push(Cmd::Replace {
                        before: o.clone(),
                        after,
                    });
                }
            }
        }
        self.exec(if cmds.len() == 1 {
            cmds.remove(0)
        } else {
            Cmd::Batch(cmds)
        });
    }

    /// Set the output transform.
    pub fn set_transform(&mut self, after: Transform) {
        let before = self.doc.transform;
        if before != after {
            self.exec(Cmd::SetTransform { before, after });
        }
    }

    /// Bring an object to the top of the stack.
    pub fn bring_to_front(&mut self, id: u64) {
        let top = self.doc.objects.iter().map(|o| o.z).max().unwrap_or(0);
        if let Some(mut o) = self.doc.get(id).cloned()
            && o.z < top
        {
            o.z = top + 1;
            self.replace(o);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Pt, RectF, Style};

    fn step(ed: &mut Editor, n: u32) -> u64 {
        let o = ed.doc_mut_for_ids().make(
            Shape::Step {
                n,
                at: Pt::new(10.0 * n as f32, 10.0),
                bbox: None,
                comment: None,
            },
            Style::default(),
        );
        let id = o.id;
        ed.add(o);
        id
    }

    #[test]
    fn undo_redo_every_operation() {
        let mut ed = Editor::new(Document::new(100, 100));
        let o = ed.doc_mut_for_ids().make(
            Shape::Rect {
                rect: RectF::new(1.0, 1.0, 10.0, 10.0),
                radius: 0.0,
            },
            Style::default(),
        );
        let id = o.id;
        ed.add(o.clone());
        let mut moved = o.clone();
        moved.shape.translate(5.0, 5.0);
        ed.replace(moved.clone());
        ed.set_transform(Transform {
            rotate: 1,
            ..Transform::default()
        });
        ed.remove(id);
        assert!(ed.doc().objects.is_empty());

        assert!(ed.undo()); // remove
        assert_eq!(ed.doc().get(id), Some(&moved));
        assert!(ed.undo()); // transform
        assert_eq!(ed.doc().transform.rotate, 0);
        assert!(ed.undo()); // move
        assert_eq!(ed.doc().get(id), Some(&o));
        assert!(ed.undo()); // add
        assert!(ed.doc().objects.is_empty());
        assert!(!ed.undo());

        for _ in 0..4 {
            assert!(ed.redo());
        }
        ed.undo();
        ed.undo();
        ed.redo();
        ed.redo();
        ed.squash(2);
        assert!(ed.undo());
        assert_eq!(
            ed.doc().transform.rotate,
            0,
            "squashed batch undone at once"
        );
        assert!(ed.doc().objects.is_empty());
        assert_eq!(ed.doc().transform.rotate, 1);
        assert!(!ed.redo());
    }

    #[test]
    fn deleting_a_step_renumbers_and_undoes_atomically() {
        let mut ed = Editor::new(Document::new(100, 100));
        let _a = step(&mut ed, 1);
        let b = step(&mut ed, 2);
        let _c = step(&mut ed, 3);
        ed.remove(b);
        let mut ns: Vec<u32> = ed
            .doc()
            .objects
            .iter()
            .filter_map(|o| match o.shape {
                Shape::Step { n, .. } => Some(n),
                _ => None,
            })
            .collect();
        ns.sort_unstable();
        assert_eq!(ns, vec![1, 2]);
        assert_eq!(ed.doc().next_step_number(), 3);
        ed.undo();
        assert_eq!(ed.doc().objects.len(), 3);
        assert_eq!(ed.doc().next_step_number(), 4);
    }
}
