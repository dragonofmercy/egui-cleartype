//! Where the glyphs are in the texture.

pub const START: u32 = 1024;

/// Rows of glyphs, filled from left to right.
pub struct Atlas {
    pub size: u32,
    x: u32,
    y: u32,
    height: u32,
}

impl Atlas {
    pub fn new(size: u32) -> Self {
        Self { size, x: 0, y: 0, height: 0 }
    }

    /// The top left corner of a free place. `None` when there is none left.
    pub fn place(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        if self.x + width > self.size {
            (self.x, self.y, self.height) = (0, self.y + self.height, 0);
        }
        if width > self.size || self.y + height > self.size {
            return None;
        }
        let place = (self.x, self.y);
        self.x += width;
        self.height = self.height.max(height);
        Some(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_never_overlap_and_end() {
        let mut atlas = Atlas::new(100);
        assert_eq!(atlas.place(90, 20), Some((0, 0)));
        assert_eq!(atlas.place(10, 5), Some((90, 0)));
        assert_eq!(atlas.place(10, 5), Some((0, 20)));
        assert_eq!(atlas.place(10, 100), None);
        assert_eq!(atlas.place(101, 1), None);
    }
}
