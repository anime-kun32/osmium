//! A read-only reader for Realm database files (file format 24, as written by current Realm SDKs), enough to walk tables of plain
//! objects: integers, bools, doubles, strings, links and lists of links. It works on bytes already in memory and never writes anything.
//!
//! Layout (all integers little-endian; a "ref" is a byte offset into the file, a "tagged" value is `v << 1 | 1`):
//! - file header: top refs [2] (u64), "T-DB", file format [2], reserved, flags (bit 0 picks the live top ref). A top ref of all ones
//!   means streaming form: the top ref is in a footer (top ref, cookie 0x3034125237E526C8) at the end.
//! - every node ("array") starts with an 8-byte header: byte 4 = flags (0x80 inner B+ tree node, 0x40 has refs, 0x20 context flag,
//!   0x18 width type: bits / multiply / ignore, 0x07 log2 width + 1), bytes 5..8 = element count (big-endian 24 bit).
//! - group (top array): [0] table names (short strings), [1] table refs.
//! - table: [0] spec ([0] types, [1] names, [2] attributes, [4] enum keys, [5] column keys), [2] cluster tree root.
//! - cluster tree: inner node (inner flag) = [0] child key offsets (a ref; 0 = compact: child i at i << depth·8), [1] tagged depth,
//!   [2] tagged size, [3..] children; leaf = [0] keys (a ref, or a tagged count: keys 0..n), [1 + column index] the column's values.
//! - column keys: index = bits 0..16, type = bits 16..22, attributes = bits 22..30 (0x10 nullable, 0x20 list, 0x40 dictionary, 0x80 set).
//! - values: integers bit-packed (1/2/4 bits unsigned, 8..64 signed; the cluster key arrays are unsigned throughout); nullable integers keep the null sentinel in element 0; links are
//!   key + 1 (0 = none); a list column holds per row a ref to a B+ tree (inner node = [0] offsets / tagged elements per child,
//!   children..., tagged size) of raw keys; strings are short (fixed width, the last byte of a slot = slot width − 1 − length),
//!   medium (has refs: offsets, blob, nulls; zero-terminated), big (has refs + context flag: one blob per string, zero-terminated) or
//!   enum (indices into the column's enum key strings).
use std::collections::HashMap;

pub type R<T> = Result<T, String>;

pub struct Realm {
    data: Vec<u8>,
    tables: Vec<(String, usize)>,
}

#[derive(Clone, Copy)]
struct Node {
    at: usize,
    size: usize,
    width: u8,
    wtype: u8,
    flags: u8,
}

impl Node {
    fn inner(&self) -> bool {
        self.flags & 0x80 != 0
    }
    fn has_refs(&self) -> bool {
        self.flags & 0x40 != 0
    }
    fn context(&self) -> bool {
        self.flags & 0x20 != 0
    }
}

/// The column types used here (Realm's numbering).
pub const INT: u8 = 0;
pub const BOOL: u8 = 1;
pub const STRING: u8 = 2;
pub const DOUBLE: u8 = 10;
pub const LINK: u8 = 12;

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub key: u64,
    spec_ndx: usize,
}
impl Column {
    pub fn kind(&self) -> u8 {
        ((self.key >> 16) & 0x3f) as u8
    }
    fn leaf(&self) -> usize {
        (self.key & 0xffff) as usize
    }
    fn attrs(&self) -> u64 {
        (self.key >> 22) & 0xff
    }
    pub fn nullable(&self) -> bool {
        self.attrs() & 0x10 != 0
    }
    pub fn list(&self) -> bool {
        self.attrs() & 0x20 != 0
    }
}

pub struct Table<'a> {
    realm: &'a Realm,
    pub name: String,
    pub columns: Vec<Column>,
    root: usize,
    enum_keys: usize,
}

/// One object: its key, and where its values are (cluster leaf, row in it).
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub key: i64,
    leaf: usize,
    ndx: usize,
}

impl Realm {
    /// Reads the header and the table list of a whole Realm file.
    pub fn open(data: Vec<u8>) -> R<Self> {
        if data.len() < 24 || &data[16..20] != b"T-DB" {
            return Err("not a Realm file".into());
        }
        let slot = (data[23] & 1) as usize;
        let format = data[20 + slot];
        if format != 24 {
            return Err(format!(
                "unsupported Realm file format {format} (supported: 24)"
            ));
        }
        let mut top = u64::from_le_bytes(data[slot * 8..slot * 8 + 8].try_into().unwrap());
        // streaming form (a file written in one go, e.g. a copy): the top ref is in a 16-byte footer, with a magic cookie
        if top == u64::MAX {
            let f = data
                .len()
                .checked_sub(16)
                .filter(|&f| f >= 24)
                .ok_or("Realm footer missing")?;
            if data[f + 8..f + 16] != 0x3034_1252_37E5_26C8u64.to_le_bytes() {
                return Err("bad Realm footer".into());
            }
            top = u64::from_le_bytes(data[f..f + 8].try_into().unwrap());
        }
        let top = usize::try_from(top).map_err(|_| "bad top ref")?;
        let mut r = Self {
            data,
            tables: vec![],
        };
        let top = r.node(top)?;
        let (names, refs) = (r.node(r.get_ref(top, 0)?)?, r.node(r.get_ref(top, 1)?)?);
        for i in 0..names.size.min(refs.size) {
            let name = r.short_string(names, i)?.unwrap_or_default();
            let t = r.get_ref(refs, i)?;
            r.tables.push((name, t));
        }
        Ok(r)
    }

    pub fn table_names(&self) -> impl Iterator<Item = &str> {
        self.tables.iter().map(|t| t.0.as_str())
    }

    /// A table by its name ("class_<ObjectName>" for SDK objects).
    pub fn table(&self, name: &str) -> R<Table<'_>> {
        let &(_, top) = self
            .tables
            .iter()
            .find(|t| t.0 == name)
            .ok_or_else(|| format!("no table {name}"))?;
        let top = self.node(top)?;
        let spec = self.node(self.get_ref(top, 0)?)?;
        let names = self.node(self.get_ref(spec, 1)?)?;
        let keys = self.node(self.get_ref(spec, 5)?)?;
        let enum_keys = if spec.size > 4 {
            self.get_ref(spec, 4)?
        } else {
            0
        };
        // backlink columns come after the named ones and have no name
        let columns = (0..names.size)
            .map(|i| {
                Ok(Column {
                    name: self.short_string(names, i)?.unwrap_or_default(),
                    key: self.get(keys, i)? as u64,
                    spec_ndx: i,
                })
            })
            .collect::<R<Vec<_>>>()?;
        Ok(Table {
            realm: self,
            name: name.into(),
            columns,
            root: self.get_ref(top, 2)?,
            enum_keys,
        })
    }

    fn node(&self, at: usize) -> R<Node> {
        let h = self
            .data
            .get(at..at + 8)
            .ok_or_else(|| format!("ref {at} outside the file"))?;
        if at % 8 != 0 || at == 0 {
            return Err(format!("bad ref {at}"));
        }
        let flags = h[4];
        let n = Node {
            at,
            size: (h[5] as usize) << 16 | (h[6] as usize) << 8 | h[7] as usize,
            width: ((1u16 << (flags & 7)) >> 1) as u8,
            wtype: (flags >> 3) & 3,
            flags,
        };
        let bytes = match n.wtype {
            0 => (n.size * n.width as usize).div_ceil(8),
            1 => n.size * n.width as usize,
            _ => n.size,
        };
        if at + 8 + bytes > self.data.len() {
            return Err(format!("node at {at} runs past the end of the file"));
        }
        Ok(n)
    }

    fn get(&self, n: Node, i: usize) -> R<i64> {
        if i >= n.size {
            return Err(format!("index {i} past node at {} ({} long)", n.at, n.size));
        }
        let d = &self.data[n.at + 8..];
        Ok(match n.width {
            0 => 0,
            w @ (1 | 2 | 4) => {
                let bit = i * w as usize;
                ((d[bit / 8] >> (bit % 8)) & ((1u8 << w) - 1)) as i64
            }
            8 => d[i] as i8 as i64,
            16 => i16::from_le_bytes(d[i * 2..i * 2 + 2].try_into().unwrap()) as i64,
            32 => i32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap()) as i64,
            _ => i64::from_le_bytes(d[i * 8..i * 8 + 8].try_into().unwrap()),
        })
    }

    /// An element of an unsigned array (cluster keys and key offsets): 8..64 bits are not sign-extended.
    fn uget(&self, n: Node, i: usize) -> R<i64> {
        let v = self.get(n, i)?;
        Ok(match n.width {
            8 => v as u8 as i64,
            16 => v as u16 as i64,
            32 => v as u32 as i64,
            _ => v,
        })
    }

    fn get_ref(&self, n: Node, i: usize) -> R<usize> {
        let v = self.get(n, i)?;
        if v < 0 || v & 1 != 0 {
            Err(format!("element {i} of node at {} is not a ref", n.at))
        } else {
            Ok(v as usize)
        }
    }

    fn bytes(&self, n: Node) -> &[u8] {
        &self.data[n.at + 8..n.at + 8 + n.size]
    }

    fn short_string(&self, n: Node, i: usize) -> R<Option<String>> {
        if i >= n.size {
            return Err("string index out of range".into());
        }
        let w = n.width as usize;
        if w == 0 {
            return Ok(Some(String::new()));
        }
        let slot = &self.data[n.at + 8 + i * w..n.at + 8 + (i + 1) * w];
        let len = (w as i64 - 1) - slot[w - 1] as i64;
        if len < 0 {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf8_lossy(&slot[..len as usize]).into_owned(),
        ))
    }

    /// A string column leaf's element.
    fn string(&self, n: Node, i: usize, enum_values: &dyn Fn() -> R<usize>) -> R<Option<String>> {
        if !n.has_refs() {
            if n.wtype == 1 {
                return self.short_string(n, i);
            }
            let values = self.node(enum_values()?)?;
            return self.string(values, self.get(n, i)? as usize, &|| {
                Err("nested enum strings".into())
            });
        }
        let blob =
            |b: &[u8]| String::from_utf8_lossy(b.strip_suffix(&[0]).unwrap_or(b)).into_owned();
        if n.context() {
            let r = self.get_ref(n, i)?;
            if r == 0 {
                return Ok(None);
            }
            return Ok(Some(blob(self.bytes(self.node(r)?))));
        }
        let (offsets, data, nulls) = (
            self.node(self.get_ref(n, 0)?)?,
            self.node(self.get_ref(n, 1)?)?,
            self.node(self.get_ref(n, 2)?)?,
        );
        if self.get(nulls, i)? != 0 {
            return Ok(None);
        }
        let begin = if i == 0 {
            0
        } else {
            self.get(offsets, i - 1)? as usize
        };
        let end = self.get(offsets, i)? as usize;
        let b = self
            .bytes(data)
            .get(begin..end)
            .ok_or("string blob out of range")?;
        Ok(Some(blob(b)))
    }

    /// Every element of a B+ tree (a list's values).
    fn bptree(&self, root: usize, out: &mut Vec<i64>) -> R<()> {
        let n = self.node(root)?;
        if n.inner() {
            for c in 1..n.size - 1 {
                self.bptree(self.get_ref(n, c)?, out)?
            }
        } else {
            for i in 0..n.size {
                out.push(self.get(n, i)?)
            }
        }
        Ok(())
    }
}

impl<'a> Table<'a> {
    pub fn column(&self, name: &str) -> R<&Column> {
        self.columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| format!("no column {name} in {}", self.name))
    }

    /// Every object, in key order.
    pub fn rows(&self) -> R<Vec<Row>> {
        let mut out = vec![];
        if self.root != 0 {
            self.walk(self.root, 0, &mut out)?
        }
        Ok(out)
    }

    /// Objects by key.
    pub fn by_key(&self) -> R<HashMap<i64, Row>> {
        Ok(self.rows()?.into_iter().map(|r| (r.key, r)).collect())
    }

    fn walk(&self, at: usize, offset: i64, out: &mut Vec<Row>) -> R<()> {
        let rm = self.realm;
        let n = rm.node(at)?;
        let first = rm.get(n, 0)?;
        if n.inner() {
            let depth = rm.get(n, 1)? >> 1;
            let keys = if first != 0 && first & 1 == 0 {
                Some(rm.node(first as usize)?)
            } else {
                None
            };
            for c in 0..n.size.saturating_sub(3) {
                let off = match keys {
                    Some(k) => rm.uget(k, c)?,
                    None => (c as i64) << (depth * 8),
                };
                self.walk(rm.get_ref(n, c + 3)?, offset + off, out)?;
            }
        } else if first & 1 == 1 {
            for i in 0..(first >> 1) as usize {
                out.push(Row {
                    key: offset + i as i64,
                    leaf: at,
                    ndx: i,
                })
            }
        } else {
            let keys = rm.node(first as usize)?;
            for i in 0..keys.size {
                out.push(Row {
                    key: offset + rm.uget(keys, i)?,
                    leaf: at,
                    ndx: i,
                })
            }
        }
        Ok(())
    }

    fn values(&self, row: Row, col: &Column) -> R<Node> {
        let rm = self.realm;
        rm.node(rm.get_ref(rm.node(row.leaf)?, 1 + col.leaf())?)
    }

    /// An integer (or bool) column's value; `None` when null.
    pub fn int(&self, row: Row, col: &str) -> R<Option<i64>> {
        let c = self.column(col)?;
        if !matches!(c.kind(), INT | BOOL) || c.list() {
            return Err(format!("{col} is not an integer column"));
        }
        let v = self.values(row, c)?;
        if c.nullable() {
            let (null, x) = (self.realm.get(v, 0)?, self.realm.get(v, row.ndx + 1)?);
            return Ok((x != null).then_some(x));
        }
        Ok(Some(self.realm.get(v, row.ndx)?))
    }

    /// A double column's value (an array of raw little-endian f64s); `None` when null (a NaN, as Realm keeps nulls there).
    pub fn double(&self, row: Row, col: &str) -> R<Option<f64>> {
        let c = self.column(col)?;
        if c.kind() != DOUBLE || c.list() {
            return Err(format!("{col} is not a double column"));
        }
        let v = self.values(row, c)?;
        let at = v.at + 8 + row.ndx * 8;
        let b = self
            .realm
            .data
            .get(at..at + 8)
            .filter(|_| row.ndx < v.size)
            .ok_or_else(|| format!("{col}: row {} past its array", row.ndx))?;
        let x = f64::from_le_bytes(b.try_into().unwrap());
        Ok((!x.is_nan()).then_some(x))
    }

    pub fn string(&self, row: Row, col: &str) -> R<Option<String>> {
        let c = self.column(col)?;
        if c.kind() != STRING || c.list() {
            return Err(format!("{col} is not a string column"));
        }
        let v = self.values(row, c)?;
        let (rm, spec_ndx, enum_keys) = (self.realm, c.spec_ndx, self.enum_keys);
        rm.string(v, row.ndx, &|| {
            if enum_keys == 0 {
                return Err("enum strings without enum keys".into());
            }
            rm.get_ref(rm.node(enum_keys)?, spec_ndx)
        })
    }

    /// A link column's target key.
    pub fn link(&self, row: Row, col: &str) -> R<Option<i64>> {
        let c = self.column(col)?;
        if c.kind() != LINK || c.list() {
            return Err(format!("{col} is not a link column"));
        }
        let k = self.realm.get(self.values(row, c)?, row.ndx)?;
        Ok((k != 0).then_some(k - 1))
    }

    /// A list-of-links column's target keys, in list order.
    pub fn links(&self, row: Row, col: &str) -> R<Vec<i64>> {
        let c = self.column(col)?;
        if c.kind() != LINK || !c.list() {
            return Err(format!("{col} is not a list of links"));
        }
        let root = self.realm.get_ref(self.values(row, c)?, row.ndx)?;
        let mut out = vec![];
        if root != 0 {
            self.realm.bptree(root, &mut out)?
        }
        Ok(out)
    }
}
