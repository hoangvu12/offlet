use super::parse::Block;

pub struct Blocks;

pub enum Edit {
    Replace { at: usize, block: Block },
    Insert { at: usize, block: Block },
    Remove { at: usize },
}

impl Blocks {
    pub fn new(source: String) -> Self {
        todo!("M6")
    }

    pub fn blocks(&self) -> &[Block] {
        todo!("M6")
    }

    pub fn apply(&mut self, edit: Edit) {
        todo!("M6")
    }

    pub fn undo(&mut self, redo: bool) -> bool {
        todo!("M6")
    }

    pub fn undo_depth(&self) -> usize {
        todo!("M6")
    }

    pub fn to_markdown(&self) -> String {
        todo!("M6")
    }
}
