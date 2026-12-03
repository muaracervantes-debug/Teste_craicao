/// Identificadores compactos dos tipos de bloco usados pelo protótipo.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockId {
    #[default]
    Air = 0,
    Ground = 1,
    Wall = 2,
}

impl BlockId {
    #[inline]
    pub const fn is_solid(self) -> bool {
        !matches!(self, Self::Air)
    }

    #[inline]
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Air),
            1 => Some(Self::Ground),
            2 => Some(Self::Wall),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wall_is_solid_and_has_stable_compact_id() {
        assert!(BlockId::Wall.is_solid());
        assert_eq!(BlockId::from_u8(2), Some(BlockId::Wall));
    }
}
