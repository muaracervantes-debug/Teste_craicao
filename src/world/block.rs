/// Identificadores compactos dos tipos de bloco usados pelo protótipo.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockId {
    #[default]
    Air = 0,
    Ground = 1,
}

impl BlockId {
    #[inline]
    pub const fn is_solid(self) -> bool {
        !matches!(self, Self::Air)
    }
}
