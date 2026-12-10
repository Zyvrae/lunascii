//! The cell grid every source renders into.

/// One character cell. `scale` is 1 for a normal cell; a cell with scale k > 1
/// is the top-left anchor of a k×k block drawn as one big glyph, and the cells
/// it covers have scale 0 and are not drawn on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub g: u8,
    pub scale: u8,
    pub rgb: [u8; 3],
    /// Cell background; black means the screen's background colour.
    pub bg: [u8; 3],
}

impl Cell {
    pub const BLANK: Cell = Cell { g: 0, scale: 1, rgb: [0, 0, 0], bg: [0, 0, 0] };
    /// A value no real cell has, used to force a redraw.
    pub const INVALID: Cell = Cell { g: 255, scale: 255, rgb: [0, 0, 0], bg: [0, 0, 0] };
    pub const COVERED: Cell = Cell { g: 0, scale: 0, rgb: [0, 0, 0], bg: [0, 0, 0] };
    #[inline]
    pub fn new(g: u8, rgb: [u8; 3]) -> Cell {
        Cell { g, scale: 1, rgb, bg: [0, 0, 0] }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        Grid { cols, rows, cells: vec![Cell::BLANK; cols * rows] }
    }
    #[inline]
    pub fn set(&mut self, c: usize, r: usize, cell: Cell) {
        if c < self.cols && r < self.rows {
            self.cells[r * self.cols + c] = cell;
        }
    }
    #[inline]
    pub fn get(&self, c: usize, r: usize) -> Cell {
        self.cells[r * self.cols + c]
    }
    pub fn clear(&mut self) {
        self.cells.fill(Cell::BLANK);
    }
    /// Writes a k×k block anchored at (c, r): the anchor gets scale k and the
    /// other cells of the block are marked covered.
    pub fn set_block(&mut self, c: usize, r: usize, k: usize, g: u8, rgb: [u8; 3]) {
        if k <= 1 {
            self.set(c, r, Cell::new(g, rgb));
            return;
        }
        for y in r..(r + k).min(self.rows) {
            for x in c..(c + k).min(self.cols) {
                self.cells[y * self.cols + x] = Cell::COVERED;
            }
        }
        self.set(c, r, Cell { g, scale: k as u8, rgb, bg: [0, 0, 0] });
    }
}
