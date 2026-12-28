use crate::ast::Lang;
use anyhow::{anyhow, Result};
use std::cell::RefCell;
use tree_sitter::{Parser, Point, Range, Tree};

thread_local! {
    static PARSER_POOL: RefCell<[Option<Parser>; 6]> = const {
        RefCell::new([None, None, None, None, None, None])
    };
}

pub fn parse_skeleton(lang: Lang, source: &str) -> Result<Tree> {
    if source.len() < 2048 || lang == Lang::Python {
        return parse_full(lang, source);
    }
    let Some(ranges) = build_skeleton_ranges(lang, source.as_bytes()) else {
        return parse_full(lang, source);
    };

    PARSER_POOL.with(|cell| {
        let mut pool = cell.borrow_mut();
        let idx = lang as usize;
        if pool[idx].is_none() {
            pool[idx] = Some(lang.new_parser()?);
        }
        let parser = pool[idx].as_mut().unwrap();
        if parser.set_included_ranges(&ranges).is_ok() {
            if let Some(tree) = parser.parse(source, None) {
                if !tree.root_node().has_error() {
                    let _ = parser.set_included_ranges(&[]);
                    return Ok(tree);
                }
            }
        }
        let _ = parser.set_included_ranges(&[]);
        parser
            .parse(source, None)
            .ok_or_else(|| anyhow!("tree-sitter parse failed"))
    })
}

pub fn parse_full(lang: Lang, source: &str) -> Result<Tree> {
    PARSER_POOL.with(|cell| {
        let mut pool = cell.borrow_mut();
        let idx = lang as usize;
        if pool[idx].is_none() {
            pool[idx] = Some(lang.new_parser()?);
        }
        let parser = pool[idx].as_mut().unwrap();
        let _ = parser.set_included_ranges(&[]);
        parser
            .parse(source, None)
            .ok_or_else(|| anyhow!("tree-sitter parse failed"))
    })
}

fn build_skeleton_ranges(lang: Lang, bytes: &[u8]) -> Option<Vec<Range>> {
    let len = bytes.len();
    let mut ranges: Vec<Range> = Vec::with_capacity(32);
    let mut seg_start_byte = 0usize;
    let mut seg_start_pt = Point { row: 0, column: 0 };

    let mut i = 0usize;
    let mut row = 0usize;
    let mut col = 0usize;
    let mut is_container_header = false;
    let mut paren_depth = 0usize;
    let mut skipped_any = false;

    while i < len {
        let b = bytes[i];
        match b {
            b'\n' => {
                row += 1;
                col = 0;
                i += 1;
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                if let Some(off) = memchr::memchr(b'\n', &bytes[i + 2..]) {
                    i += 2 + off + 1;
                    row += 1;
                    col = 0;
                } else {
                    col += len - i;
                    i = len;
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                let nested = lang == Lang::Rust;
                i += 2;
                col += 2;
                let mut cdepth = 1usize;
                while i < len && cdepth > 0 {
                    if bytes[i] == b'\n' {
                        row += 1;
                        col = 0;
                        i += 1;
                    } else if nested && i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        cdepth += 1;
                        i += 2;
                        col += 2;
                    } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        cdepth -= 1;
                        i += 2;
                        col += 2;
                    } else {
                        i += 1;
                        col += 1;
                    }
                }
            }
            b'"' | b'`' => {
                let quote = b;
                i += 1;
                col += 1;
                while i < len {
                    let c = bytes[i];
                    if c == b'\\' && quote != b'`' {
                        if i + 1 < len && bytes[i + 1] == b'\n' {
                            row += 1;
                            col = 0;
                        } else {
                            col += 2;
                        }
                        i = (i + 2).min(len);
                    } else if c == b'\n' {
                        row += 1;
                        col = 0;
                        i += 1;
                    } else if c == quote {
                        i += 1;
                        col += 1;
                        break;
                    } else {
                        i += 1;
                        col += 1;
                    }
                }
            }
            b'\'' => {
                if lang == Lang::Rust {
                    if let Some(adv) = rust_char_literal_len(&bytes[i..]) {
                        i += adv;
                        col += adv;
                    } else {
                        i += 1;
                        col += 1;
                    }
                } else {
                    i += 1;
                    col += 1;
                    while i < len {
                        let c = bytes[i];
                        if c == b'\\' {
                            i = (i + 2).min(len);
                            col += 2;
                        } else if c == b'\n' {
                            row += 1;
                            col = 0;
                            i += 1;
                            break;
                        } else if c == b'\'' {
                            i += 1;
                            col += 1;
                            break;
                        } else {
                            i += 1;
                            col += 1;
                        }
                    }
                }
            }
            b'(' | b'[' => {
                paren_depth += 1;
                i += 1;
                col += 1;
            }
            b')' | b']' => {
                paren_depth = paren_depth.saturating_sub(1);
                i += 1;
                col += 1;
            }
            b';' if paren_depth == 0 => {
                is_container_header = false;
                i += 1;
                col += 1;
            }
            b'{' if paren_depth == 0 => {
                let after_open_byte = i + 1;
                let after_open_pt = Point {
                    row,
                    column: col + 1,
                };
                if is_container_header {
                    is_container_header = false;
                    i = after_open_byte;
                    col += 1;
                    continue;
                }
                if let Some((close_byte, close_row, close_col)) =
                    scan_to_matching_brace(lang, bytes, after_open_byte, row, col + 1)
                {
                    let interior = &bytes[after_open_byte..close_byte];
                    if interior.len() >= 48 {
                        ranges.push(Range {
                            start_byte: seg_start_byte,
                            end_byte: after_open_byte,
                            start_point: seg_start_pt,
                            end_point: after_open_pt,
                        });
                        seg_start_byte = close_byte;
                        seg_start_pt = Point {
                            row: close_row,
                            column: close_col,
                        };
                        skipped_any = true;
                    }
                    is_container_header = false;
                    i = close_byte + 1;
                    row = close_row;
                    col = close_col + 1;
                } else {
                    return None;
                }
            }
            b'}' if paren_depth == 0 => {
                is_container_header = false;
                i += 1;
                col += 1;
            }
            c if is_ident_start(c) => {
                if lang == Lang::Rust {
                    if let Some((new_i, new_row, new_col)) =
                        try_skip_rust_raw_string(bytes, i, row, col)
                    {
                        i = new_i;
                        row = new_row;
                        col = new_col;
                        continue;
                    }
                }
                let start = i;
                i += 1;
                while i < len && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                col += i - start;
                if paren_depth == 0 {
                    let ident = &bytes[start..i];
                    if matches!(
                        ident,
                        b"impl" | b"trait" | b"mod" | b"class" | b"namespace" | b"interface"
                    ) {
                        is_container_header = true;
                    }
                }
            }
            _ => {
                i += 1;
                col += 1;
            }
        }
    }

    if !skipped_any {
        return None;
    }
    if seg_start_byte < len {
        ranges.push(Range {
            start_byte: seg_start_byte,
            end_byte: len,
            start_point: seg_start_pt,
            end_point: Point { row, column: col },
        });
    }
    Some(ranges)
}

fn scan_to_matching_brace(
    lang: Lang,
    bytes: &[u8],
    mut i: usize,
    mut row: usize,
    mut col: usize,
) -> Option<(usize, usize, usize)> {
    let len = bytes.len();
    let mut depth = 1usize;
    while i < len {
        let b = bytes[i];
        match b {
            b'\n' => {
                row += 1;
                col = 0;
                i += 1;
            }
            b'{' => {
                depth += 1;
                i += 1;
                col += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((i, row, col));
                }
                i += 1;
                col += 1;
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                if let Some(off) = memchr::memchr(b'\n', &bytes[i + 2..]) {
                    i += 2 + off + 1;
                    row += 1;
                    col = 0;
                } else {
                    return None;
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                let nested = lang == Lang::Rust;
                i += 2;
                col += 2;
                let mut cdepth = 1usize;
                while i < len && cdepth > 0 {
                    if bytes[i] == b'\n' {
                        row += 1;
                        col = 0;
                        i += 1;
                    } else if nested && i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        cdepth += 1;
                        i += 2;
                        col += 2;
                    } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        cdepth -= 1;
                        i += 2;
                        col += 2;
                    } else {
                        i += 1;
                        col += 1;
                    }
                }
            }
            b'"' | b'`' => {
                let quote = b;
                i += 1;
                col += 1;
                while i < len {
                    let c = bytes[i];
                    if c == b'\\' && quote != b'`' {
                        if i + 1 < len && bytes[i + 1] == b'\n' {
                            row += 1;
                            col = 0;
                        } else {
                            col += 2;
                        }
                        i = (i + 2).min(len);
                    } else if c == b'\n' {
                        row += 1;
                        col = 0;
                        i += 1;
                    } else if c == quote {
                        i += 1;
                        col += 1;
                        break;
                    } else {
                        i += 1;
                        col += 1;
                    }
                }
            }
            b'\'' => {
                if lang == Lang::Rust {
                    if let Some(adv) = rust_char_literal_len(&bytes[i..]) {
                        i += adv;
                        col += adv;
                    } else {
                        i += 1;
                        col += 1;
                    }
                } else {
                    i += 1;
                    col += 1;
                    while i < len {
                        let c = bytes[i];
                        if c == b'\\' {
                            i = (i + 2).min(len);
                            col += 2;
                        } else if c == b'\n' {
                            row += 1;
                            col = 0;
                            i += 1;
                            break;
                        } else if c == b'\'' {
                            i += 1;
                            col += 1;
                            break;
                        } else {
                            i += 1;
                            col += 1;
                        }
                    }
                }
            }
            b'r' | b'b' | b'c' if lang == Lang::Rust => {
                if let Some((new_i, new_row, new_col)) =
                    try_skip_rust_raw_string(bytes, i, row, col)
                {
                    i = new_i;
                    row = new_row;
                    col = new_col;
                } else {
                    i += 1;
                    col += 1;
                    while i < len && is_ident_continue(bytes[i]) {
                        i += 1;
                        col += 1;
                    }
                }
            }
            _ => {
                i += 1;
                col += 1;
            }
        }
    }
    None
}

#[inline]
fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

#[inline]
fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

#[inline]
fn rust_char_literal_len(s: &[u8]) -> Option<usize> {
    if s.len() < 3 {
        return None;
    }
    if s[1] == b'\\' {
        let max_end = s.len().min(14);
        for (idx, &b) in s[2..max_end].iter().enumerate() {
            if b == b'\n' {
                return None;
            }
            if b == b'\'' {
                return Some(2 + idx + 1);
            }
        }
        None
    } else {
        let first = s[1];
        if first == b'\n' || first == b'\'' {
            return None;
        }
        let char_len = if first < 0x80 {
            1
        } else if first & 0xE0 == 0xC0 {
            2
        } else if first & 0xF0 == 0xE0 {
            3
        } else {
            4
        };
        if s.len() > 1 + char_len && s[1 + char_len] == b'\'' {
            Some(1 + char_len + 1)
        } else {
            None
        }
    }
}

fn try_skip_rust_raw_string(
    bytes: &[u8],
    start: usize,
    mut row: usize,
    mut col: usize,
) -> Option<(usize, usize, usize)> {
    let len = bytes.len();
    let mut i = start;
    if (bytes[i] == b'b' || bytes[i] == b'c') && i + 1 < len && bytes[i + 1] == b'r' {
        i += 2;
    } else if bytes[i] == b'r' {
        i += 1;
    } else {
        return None;
    }
    let mut hashes = 0usize;
    while i < len && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if i >= len || bytes[i] != b'"' {
        return None;
    }
    col += (i + 1) - start;
    i += 1;
    while i < len {
        let c = bytes[i];
        if c == b'\n' {
            row += 1;
            col = 0;
            i += 1;
        } else if c == b'"' {
            if hashes == 0 {
                return Some((i + 1, row, col + 1));
            }
            if i + 1 + hashes <= len && bytes[i + 1..i + 1 + hashes].iter().all(|&x| x == b'#') {
                return Some((i + 1 + hashes, row, col + 1 + hashes));
            }
            i += 1;
            col += 1;
        } else {
            i += 1;
            col += 1;
        }
    }
    None
}
