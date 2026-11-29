//! CRO loading over a synthetic CRS and two CROs laid out as 3dbrew's `CRO0` describes

use super::*;
use std::cell::RefCell;

/// 4 MiB of flat guest memory
struct Fake(RefCell<Vec<u8>>);

impl Fake {
    fn new() -> Fake {
        Fake(RefCell::new(vec![0; 0x40_0000]))
    }
    fn load(&self, at: u32, bytes: &[u8]) {
        self.0.borrow_mut()[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);
    }
}

impl Guest for Fake {
    fn read8(&self, address: u32) -> u8 {
        self.0.borrow()[address as usize]
    }
    fn read32(&self, address: u32) -> u32 {
        let m = self.0.borrow();
        u32::from_le_bytes(m[address as usize..address as usize + 4].try_into().unwrap())
    }
    fn write8(&self, address: u32, value: u8) {
        self.0.borrow_mut()[address as usize] = value;
    }
    fn write32(&self, address: u32, value: u32) {
        self.0.borrow_mut()[address as usize..address as usize + 4].copy_from_slice(&value.to_le_bytes());
    }
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// a relocation entry: target tag, type, batch end, addend (12 bytes)
fn relocation(tag: u32, kind: u8, end: bool, addend: u32) -> Vec<u8> {
    let mut out = tag.to_le_bytes().to_vec();
    out.extend([kind, end as u8, 0, 0]);
    out.extend(addend.to_le_bytes());
    out
}

/// a one-export tree: node 0's left is the end node 1, which names export 0
fn one_export_tree() -> Vec<u8> {
    let node = |test: u16, left: u16, right: u16, export: u16| {
        [test, left, right, export].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()
    };
    [node(0, 0x8001, 0, 0), node(0, 0, 0, 0)].concat()
}

/// the tables of a module, in file order (3dbrew CRO0 and Azahar's offset order)
#[derive(Default)]
struct Tables {
    code: Vec<u8>,
    name: Vec<u8>,
    segments: Vec<u8>,
    export_named: Vec<u8>,
    export_tree: Vec<u8>,
    export_indexed: Vec<u8>,
    export_strings: Vec<u8>,
    import_module: Vec<u8>,
    external: Vec<u8>,
    import_named: Vec<u8>,
    import_indexed: Vec<u8>,
    import_anonymous: Vec<u8>,
    import_strings: Vec<u8>,
    static_anonymous: Vec<u8>,
    internal: Vec<u8>,
    static_relocations: Vec<u8>,
    data: Vec<u8>,
    on_unresolved: u32,
}

/// the offsets each table lands at, for the tests' expectations
struct Layout {
    code: u32,
    data: u32,
    export_strings: u32,
    import_strings: u32,
    size: u32,
}

fn set(image: &mut [u8], index: u32, value: u32) {
    let at = (0x80 + index * 4) as usize;
    image[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// lays the tables out after the header; empty tables sit at the cursor, as in real files
fn build(t: &Tables) -> (Vec<u8>, Layout) {
    let mut image = vec![0u8; HEADER_SIZE as usize];
    image[0x80..0x84].copy_from_slice(b"CRO0");
    let put = |image: &mut Vec<u8>, offset: u32, count: Option<u32>, bytes: &[u8], size: u32| {
        while image.len() % 4 != 0 {
            image.push(0);
        }
        let at = image.len() as u32;
        image.extend_from_slice(bytes);
        set(image, offset, at);
        if let Some(count) = count {
            set(image, count, bytes.len() as u32 / size);
        }
        at
    };
    let code = put(&mut image, f::CODE_OFFSET, Some(f::CODE_SIZE), &t.code, 1);
    put(&mut image, f::MODULE_NAME_OFFSET, Some(f::MODULE_NAME_SIZE), &t.name, 1);
    put(&mut image, f::SEGMENT_TABLE, Some(f::SEGMENT_NUM), &t.segments, 12);
    put(&mut image, f::EXPORT_NAMED, Some(f::EXPORT_NAMED_NUM), &t.export_named, 8);
    put(&mut image, f::EXPORT_TREE, Some(f::EXPORT_TREE_NUM), &t.export_tree, 8);
    put(&mut image, f::EXPORT_INDEXED, Some(f::EXPORT_INDEXED + 1), &t.export_indexed, 4);
    let export_strings = put(&mut image, f::EXPORT_STRINGS, Some(f::EXPORT_STRINGS_SIZE), &t.export_strings, 1);
    put(&mut image, f::IMPORT_MODULE, Some(f::IMPORT_MODULE_NUM), &t.import_module, 20);
    put(&mut image, f::EXTERNAL_RELOCATION, Some(f::EXTERNAL_RELOCATION_NUM), &t.external, 12);
    put(&mut image, f::IMPORT_NAMED, Some(f::IMPORT_NAMED_NUM), &t.import_named, 8);
    put(&mut image, f::IMPORT_INDEXED, Some(f::IMPORT_INDEXED_NUM), &t.import_indexed, 8);
    put(&mut image, f::IMPORT_ANONYMOUS, Some(f::IMPORT_ANONYMOUS_NUM), &t.import_anonymous, 8);
    let import_strings = put(&mut image, f::IMPORT_STRINGS, Some(f::IMPORT_STRINGS_SIZE), &t.import_strings, 1);
    put(&mut image, f::STATIC_ANONYMOUS, Some(f::STATIC_ANONYMOUS_NUM), &t.static_anonymous, 8);
    put(&mut image, f::INTERNAL_RELOCATION, Some(f::INTERNAL_RELOCATION_NUM), &t.internal, 12);
    put(&mut image, f::STATIC_RELOCATION, Some(f::STATIC_RELOCATION_NUM), &t.static_relocations, 12);
    let data = put(&mut image, f::DATA_OFFSET, Some(f::DATA_OFFSET + 1), &t.data, 1);
    while image.len() % 0x1000 != 0 {
        image.push(0);
    }
    let size = image.len() as u32;
    set(&mut image, f::FILE_SIZE, size);
    set(&mut image, f::ON_UNRESOLVED, t.on_unresolved);
    (image, Layout { code, data, export_strings, import_strings, size })
}

/// a segment entry
fn segment(offset: u32, size: u32, kind: u32) -> Vec<u8> {
    words(&[offset, size, kind])
}

/// a segment tag: index in bits 0-3, offset above
fn tag(index: u32, offset: u32) -> u32 {
    index | (offset << 4)
}

const CRS_AT: u32 = 0x0020_0000;
const EXE_TEXT: u32 = 0x0010_0000;
const A_AT: u32 = 0x0030_0000;
const B_AT: u32 = 0x0034_0000;
const A_DATA: u32 = 0x0038_0000;
const A_BSS: u32 = 0x0039_0000;

/// the static module: describes the exe's text at its real address, exports "foo" at text + 0x80
fn crs() -> (Vec<u8>, Layout) {
    let mut t = Tables { name: b"static\0".to_vec(), ..Default::default() };
    t.segments = segment(EXE_TEXT, 0x1000, 0);
    t.export_strings = b"foo\0".to_vec();
    t.export_tree = one_export_tree();
    t.export_named = vec![0; 8]; // sized first, so filling it in moves nothing
    let (_, layout) = build(&t);
    t.export_named = words(&[layout.export_strings, tag(0, 0x80)]);
    build(&t)
}

/// module A: code 0x40 bytes, data 8, bss 0x10; exports "bar" at code + 0x10; imports "foo"
/// into code + 0x20 (addend 4); an internal relocation puts code + 0x10 into .data[0]
fn module_a() -> (Vec<u8>, Layout) {
    let mut t = Tables { code: vec![0; 0x40], name: b"A\0".to_vec(), data: vec![0; 8], ..Default::default() };
    t.export_strings = b"bar\0".to_vec();
    t.export_tree = one_export_tree();
    t.import_strings = b"foo\0".to_vec();
    t.external = relocation(tag(0, 0x20), 2, true, 4);
    t.internal = relocation(tag(2, 0), 2, false, 0x10)
        .into_iter()
        .enumerate()
        .map(|(i, b)| if i == 5 { 0 } else { b }) // symbol segment 0 (byte 5)
        .collect();
    t.on_unresolved = tag(0, 0x30);
    // the tables that hold offsets are sized first, filled once the layout is known
    t.segments = vec![0; 48];
    t.export_named = vec![0; 8];
    t.import_named = vec![0; 8];
    let (_, l) = build(&t);
    t.segments = [segment(l.code, 0x40, 0), segment(0, 0, 1), segment(l.data, 8, 2), segment(0, 0x10, 3)].concat();
    let (_, l) = build(&t);
    t.export_named = words(&[l.export_strings, tag(0, 0x10)]);
    let (_, l) = build(&t);
    t.import_named = words(&[l.import_strings, layout_external(&t)]);
    build(&t)
}

/// module B imports "bar" (from A) into its code + 8
fn module_b() -> (Vec<u8>, Layout) {
    let mut t = Tables { code: vec![0; 0x20], name: b"B\0".to_vec(), ..Default::default() };
    t.import_strings = b"bar\0".to_vec();
    t.external = relocation(tag(0, 8), 2, true, 0);
    t.on_unresolved = tag(0, 0x1C);
    t.segments = vec![0; 12];
    t.import_named = vec![0; 8];
    let (_, l) = build(&t);
    t.segments = segment(l.code, 0x20, 0);
    let (_, l) = build(&t);
    t.import_named = words(&[l.import_strings, layout_external(&t)]);
    build(&t)
}

/// where the external relocation table lands (relative, as the file stores it)
fn layout_external(t: &Tables) -> u32 {
    let (image, _) = build(t);
    u32::from_le_bytes(image[(0x80 + f::EXTERNAL_RELOCATION * 4) as usize..][..4].try_into().unwrap())
}

fn boot(g: &Fake) -> Layout {
    let (image, layout) = crs();
    g.load(CRS_AT, &image);
    let crs = Cro::new(g, CRS_AT);
    crs.init_crs();
    crs.rebase(0, layout.size, 0, 0, 0, 0, true).expect("the CRS rebases");
    layout
}

#[test]
fn a_module_rebases_relocates_and_links_against_the_crs() {
    let g = Fake::new();
    boot(&g);
    let (image, l) = module_a();
    g.load(A_AT, &image);
    let a = Cro::new(&g, A_AT);
    a.rebase(CRS_AT, l.size, A_DATA, 0x10, A_BSS, 0x10, false).expect("A rebases");
    let code = A_AT + l.code;
    assert_eq!(a.module_name(), "A");
    assert_eq!(a.code(), (code, 0x40), "the code segment moved to the module's address");
    assert_eq!(a.tag_address(tag(2, 4)), A_DATA + 4, ".data moved to the title's buffer");
    assert_eq!(a.tag_address(tag(3, 0)), A_BSS, ".bss moved to the title's buffer");
    assert_eq!(g.read32(A_AT + l.data), code + 0x10, "internal relocation into .data, in the image");
    assert_eq!(g.read32(code + 0x20), code + 0x30 + 4, "unlinked imports point at on-unresolved");
    a.link(CRS_AT, false).expect("A links");
    assert_eq!(g.read32(code + 0x20), EXE_TEXT + 0x80 + 4, "foo resolved from the CRS, plus the addend");
    a.register(CRS_AT, true);
    let crs = Cro::new(&g, CRS_AT);
    assert_eq!((crs.next(), a.previous(), a.next()), (A_AT, A_AT, 0), "A heads the auto-link list");
    assert_eq!(a.find_export(b"bar"), code + 0x10);
    assert_eq!(a.find_export(b"baz"), 0);
    a.unlink(CRS_AT).expect("A unlinks");
    assert_eq!(g.read32(code + 0x20), code + 0x30 + 4, "unlink points the import back at on-unresolved");
    a.unregister(CRS_AT);
    assert_eq!((crs.next(), a.next(), a.previous()), (0, 0, 0));
    a.clear_relocations().expect("clears");
    assert_eq!(g.read32(code + 0x20), 0);
    a.unrebase(false);
    assert_eq!(a.get(f::CODE_OFFSET), l.code, "the header is file-relative again");
    assert_eq!(g.read32(A_AT + a.get(f::SEGMENT_TABLE)), l.code, "segment 0 is file-relative again");
    assert_eq!(g.read32(A_AT + a.get(f::SEGMENT_TABLE) + 36), 0, ".bss has no offset in the file");
}

#[test]
fn a_module_loaded_later_resolves_the_imports_of_one_loaded_before_it() {
    let g = Fake::new();
    boot(&g);
    let (image, lb) = module_b();
    g.load(B_AT, &image);
    let b = Cro::new(&g, B_AT);
    b.rebase(CRS_AT, lb.size, 0, 0, 0, 0, false).expect("B rebases");
    b.link(CRS_AT, false).expect("B links with nothing to import yet");
    b.register(CRS_AT, true);
    let b_code = B_AT + lb.code;
    assert_eq!(g.read32(b_code + 8), b_code + 0x1C, "bar is unresolved while A is not loaded");
    let missing_before = b.unresolved_imports();
    assert!(!missing_before.is_empty(), "B names its unresolved import");
    let (image, la) = module_a();
    g.load(A_AT, &image);
    let a = Cro::new(&g, A_AT);
    a.rebase(CRS_AT, la.size, A_DATA, 0x10, A_BSS, 0x10, false).expect("A rebases");
    a.link(CRS_AT, true).expect("A links (LoadCRO_New)");
    a.register(CRS_AT, true);
    assert_eq!(g.read32(b_code + 8), A_AT + la.code + 0x10, "A's export reached B's import");
    assert_eq!(b.unresolved_imports().len(), missing_before.len() - 1, "and no longer names it: {missing_before:?}");
    let crs = Cro::new(&g, CRS_AT);
    assert_eq!((crs.next(), b.next(), a.next(), Cro::new(&g, B_AT).previous()), (B_AT, A_AT, 0, A_AT));
    a.unlink(CRS_AT).expect("A unlinks");
    assert_eq!(g.read32(b_code + 8), b_code + 0x1C, "unloading A resets B's import");
    a.unregister(CRS_AT);
    assert_eq!((crs.next(), b.next(), b.previous()), (B_AT, 0, B_AT), "B is head and tail again");
}

#[test]
fn fix_crops_the_link_tables_and_keeps_whole_pages() {
    let g = Fake::new();
    boot(&g);
    let (image, l) = module_a();
    g.load(A_AT, &image);
    let a = Cro::new(&g, A_AT);
    a.rebase(CRS_AT, l.size, A_DATA, 0x10, A_BSS, 0x10, false).unwrap();
    a.link(CRS_AT, false).unwrap();
    let fixed = a.fix(3);
    assert!(a.is_fixed() && a.is_loaded());
    assert_eq!(fixed % 0x1000, 0);
    assert_eq!(a.fixed_size(), fixed);
    assert_eq!(a.get(f::IMPORT_NAMED_NUM), 0, "level 3 drops the import tables");
    assert_eq!(a.get(f::EXPORT_NAMED_NUM), 0, "level 3 drops the exports too");
    assert_eq!(a.code().0, A_AT + l.code, "the segment table stays");
}

#[test]
fn a_bad_header_is_refused_as_a_format_error() {
    let g = Fake::new();
    boot(&g);
    let (mut image, l) = module_a();
    image[0x80] = b'X';
    g.load(A_AT, &image);
    let a = Cro::new(&g, A_AT);
    assert_eq!(a.rebase(CRS_AT, l.size, A_DATA, 0x10, A_BSS, 0x10, false), Err(format_error(0x11)));
    let (image, l) = module_a();
    g.load(A_AT, &image);
    assert_eq!(
        Cro::new(&g, A_AT).rebase(CRS_AT, l.size, A_DATA, 4, A_BSS, 0x10, false),
        Err(ERROR_BUFFER_TOO_SMALL),
        ".data bigger than the title's buffer"
    );
}
