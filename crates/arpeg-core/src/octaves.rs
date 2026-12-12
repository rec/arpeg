//! Authored octave layers and their source/layer traversal order.

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Traversal {
    #[default]
    NotesFirst,
    OctavesFirst,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Octaves {
    pub offsets: Vec<i64>,
    pub traversal: Traversal,
}

impl Default for Octaves {
    fn default() -> Self {
        Self {
            offsets: vec![0],
            traversal: Traversal::NotesFirst,
        }
    }
}

impl Octaves {
    pub fn indices(&self, size: usize, reverse: bool) -> Result<Vec<(usize, usize)>, &'static str> {
        Ok(self.iter_indices(size, reverse)?.collect())
    }

    pub(crate) fn iter_indices(
        &self,
        size: usize,
        reverse: bool,
    ) -> Result<impl ExactSizeIterator<Item = (usize, usize)> + Clone, &'static str> {
        let layers = self.offsets.len();
        let count = size.saturating_mul(layers);
        if count > 65_536 {
            return Err("octave expansion exceeds 65536 entries");
        }
        Ok((0..count).map(move |rank| {
            let (i, j) = match self.traversal {
                Traversal::NotesFirst => (rank % size, rank / size),
                Traversal::OctavesFirst => (rank / layers, rank % layers),
            };
            (i, if reverse { layers - 1 - j } else { j })
        }))
    }
}
