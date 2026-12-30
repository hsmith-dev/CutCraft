//! A library with its undo history.

use crate::edit::{Edit, EditError, MediaLengths};
use crate::model::{Library, SequenceRef};

/// How many steps back [`Document::undo`] can go.
const STEPS: usize = 200;

#[derive(Clone, Debug)]
pub struct Document {
    library: Library,
    undo: Vec<Library>,
    redo: Vec<Library>,
    /// Changed since [`Document::mark_saved`].
    dirty: bool,
}

impl Document {
    pub fn new(library: Library) -> Document {
        Document { library, undo: Vec::new(), redo: Vec::new(), dirty: false }
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Changes the library in one undoable step. Nothing is recorded when `change` leaves it as it was.
    pub fn change<T>(&mut self, change: impl FnOnce(&mut Library) -> T) -> T {
        let before = self.library.clone();
        let out = change(&mut self.library);
        if self.library != before {
            self.undo.push(before);
            if self.undo.len() > STEPS {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.dirty = true;
        }
        out
    }

    /// Applies an edit to a sequence as more of the step before it, so that one undo takes both back: for a change
    /// made little by little, as while something is dragged. With no step before it, it is a step of its own.
    pub fn edit_more(&mut self, at: SequenceRef, edit: Edit) -> Result<(), EditError> {
        let steps = self.undo.len();
        let done = self.edit(at, edit);
        if done.is_ok() && steps > 0 && self.undo.len() > steps {
            self.undo.pop();
        }
        done
    }

    /// Applies an edit to a sequence, in one undoable step.
    pub fn edit(&mut self, at: SequenceRef, edit: Edit) -> Result<(), EditError> {
        let Some(event) = self.library.events.get(at.event) else { return Err(EditError::WrongPlace) };
        let media: MediaLengths = event.media_lengths();
        self.change(|library| match library.events.get_mut(at.event).and_then(|event| event.sequences.get_mut(at.sequence)) {
            Some(sequence) => sequence.apply(edit, &media),
            None => Err(EditError::WrongPlace),
        })
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.library, before));
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.library, after));
        self.dirty = true;
        true
    }
}
