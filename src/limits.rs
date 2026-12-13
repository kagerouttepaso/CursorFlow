pub const LINKS: usize = 40;
pub const MAX_SPARKS: usize = 320;
pub const DENSE_LINKS: usize = 8;
pub const MAX_SEGMENTS: usize = 2 * (LINKS + DENSE_LINKS);
pub const GROUP_SIZE: usize = 4;
pub const CURTAIN_ROWS: usize = 6;
const _: () = assert!(MAX_SEGMENTS / GROUP_SIZE <= 32);
const _: () = assert!(MAX_SEGMENTS.is_multiple_of(GROUP_SIZE));
