//! Reversible edits without copying a stroke or its cached preview.
enum Change<T> {
    Remove(usize),
    Insert(usize, T),
}
pub struct History<T> {
    items: Vec<T>,
    undo: Vec<Change<T>>,
    redo: Vec<Change<T>>,
}
impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            items: vec![],
            undo: vec![],
            redo: vec![],
        }
    }
}
impl<T> History<T> {
    pub fn items(&self) -> &[T] {
        &self.items
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn push(&mut self, item: T) {
        self.undo.push(Change::Remove(self.items.len()));
        self.items.push(item);
        self.redo.clear()
    }
    pub fn remove_last_matching(&mut self, test: impl Fn(&T) -> bool) {
        if let Some(i) = self.items.iter().rposition(test) {
            self.undo.push(Change::Insert(i, self.items.remove(i)));
            self.redo.clear();
        }
    }
    pub fn for_each_mut(&mut self, mut visit: impl FnMut(&mut T)) {
        for item in &mut self.items {
            visit(item)
        }
        for change in self.undo.iter_mut().chain(&mut self.redo) {
            if let Change::Insert(_, item) = change {
                visit(item)
            }
        }
    }
    fn reverse(&mut self, edit: Change<T>) -> Change<T> {
        match edit {
            Change::Remove(i) => Change::Insert(i, self.items.remove(i)),
            Change::Insert(i, item) => {
                self.items.insert(i, item);
                Change::Remove(i)
            }
        }
    }
    pub fn undo(&mut self) {
        if let Some(edit) = self.undo.pop() {
            let inverse = self.reverse(edit);
            self.redo.push(inverse)
        }
    }
    pub fn redo(&mut self) {
        if let Some(edit) = self.redo.pop() {
            let inverse = self.reverse(edit);
            self.undo.push(inverse)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn erase_move_restore_preserves_stack() {
        let mut h = History::default();
        h.push(1);
        h.push(2);
        h.push(3);
        h.remove_last_matching(|x| *x <= 2);
        assert_eq!(h.items(), [1, 3]);
        h.for_each_mut(|x| *x += 10);
        h.undo();
        assert_eq!(h.items(), [11, 12, 13]);
        h.redo();
        assert_eq!(h.items(), [11, 13]);
        h.undo();
        h.undo();
        h.push(16);
        assert!(!h.can_redo());
        assert_eq!(h.items(), [11, 12, 16]);
    }
}
