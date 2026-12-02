//! ClickHouse's types: a type's name as the server writes it, read into its parts ([`parse`]), written
//! back on one line ([`Named`]'s `Display`), and as a type descriptor ([`slot`]).
//!
//! The name says everything: `Nullable(T)` is the one way a value may be NULL, `Array`, `Tuple` and
//! `Map` nest, and `LowCardinality(T)` is `T` stored another way. As the format's rules say
//! (spec/README.md): a `String` is ill-formed UTF-8 text, since ClickHouse holds any bytes in one,
//! and a `FixedString(N)` the same of exactly N bytes; a `DateTime` and a `DateTime64` are instants,
//! whose zone is how the column prints, never part of a value; an `Enum8` or `Enum16` is text that
//! is one of its labels; a `Tuple` with names is a struct and one without a tuple; a `Map`, whose
//! keys may repeat, is an array of `{ key, value }` structs; a `Variant` is a union, and holds NULL
//! with no `Nullable` around it; the geometric types are the tuples and arrays they are sugar for.
//!
//! A type the run time has no reading of yet is refused by name ([`Unread`]), so that a statement
//! is never typed with a value it could not decode: the semi-structured types (`JSON`, `Dynamic`),
//! an aggregate function's state, the intervals and the times of day.

use reylo_engine_core::types::{Bounds, DateType, DecimalType, Field, FloatType, InstantType, Kind, Size, SizeUnit, Slot, TextType, TupleType, Type};

/// A type as ClickHouse names it: its name, and the arguments in its parentheses.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub args: Vec<Arg>,
}

/// One argument of a type's name.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    /// A type: the `String` of `Array(String)`.
    Type(Named),
    /// A member and its type: the `x Float64` of `Tuple(x Float64)`.
    Member(String, Named),
    /// A number: the `18` of `Decimal(18, 4)`.
    Number(String),
    /// A string, unescaped: the `UTC` of `DateTime('UTC')`.
    Text(String),
    /// An enum's label, unescaped, and its number: `'admin' = 1`.
    Label(String, i64),
    /// Anything else, as written: a `JSON` type's `max_dynamic_paths = 8` or `SKIP a.b`.
    Other(String),
}

/// A type the run time does not read yet, by its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Unread(pub String);

/// The type `text` names, or `None` where it is no type's name.
pub fn parse(text: &str) -> Option<Named> {
    let mut p = Parser { text, b: text.as_bytes(), i: 0 };
    let named = p.named()?;
    p.space();
    (p.i == p.b.len()).then_some(named)
}

struct Parser<'a> {
    text: &'a str,
    b: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.b.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.space();
        self.b.get(self.i).copied()
    }

    /// A name: letters, digits and `_`, with dots between its parts as a JSON path has them, or one
    /// quoted with backquotes or double quotes.
    fn name(&mut self) -> Option<String> {
        match self.peek()? {
            quote @ (b'`' | b'"') => self.quoted(quote),
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = self.i;
                while self.b.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                    self.i += 1;
                }
                Some(self.text[start..self.i].to_string())
            }
            _ => None,
        }
    }

    /// A string or a quoted name from its opening quote, unescaped: a backslash escapes the
    /// character after it, and the quote written twice is itself.
    fn quoted(&mut self, quote: u8) -> Option<String> {
        let mut out = Vec::new();
        self.i += 1;
        loop {
            match *self.b.get(self.i)? {
                b'\\' => {
                    let (byte, length) = match *self.b.get(self.i + 1)? {
                        b'n' => (b'\n', 2),
                        b't' => (b'\t', 2),
                        b'r' => (b'\r', 2),
                        b'0' => (0, 2),
                        b'b' => (8, 2),
                        b'f' => (12, 2),
                        b'a' => (7, 2),
                        b'v' => (11, 2),
                        b'e' => (27, 2),
                        b'x' => (u8::from_str_radix(self.text.get(self.i + 2..self.i + 4)?, 16).ok()?, 4),
                        other => (other, 2),
                    };
                    out.push(byte);
                    self.i += length;
                }
                c if c == quote && self.b.get(self.i + 1) == Some(&quote) => {
                    out.push(quote);
                    self.i += 2;
                }
                c if c == quote => {
                    self.i += 1;
                    break;
                }
                c => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
        // A label that is no UTF-8 is read as the text a client would show for it.
        Some(String::from_utf8_lossy(&out).into_owned())
    }

    fn number(&mut self) -> Option<String> {
        let start = self.i;
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        let digits = self.i;
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            self.i += 1;
        }
        (self.i > digits).then(|| self.text[start..self.i].to_string())
    }

    fn named(&mut self) -> Option<Named> {
        let name = self.name()?;
        self.arguments(name)
    }

    /// The type of `name`, with the arguments that follow it in parentheses.
    fn arguments(&mut self, name: String) -> Option<Named> {
        let mut args = Vec::new();
        if self.peek() == Some(b'(') {
            self.i += 1;
            if self.peek() == Some(b')') {
                self.i += 1;
                return Some(Named { name, args });
            }
            loop {
                args.push(self.arg()?);
                match self.peek()? {
                    b',' => self.i += 1,
                    b')' => {
                        self.i += 1;
                        break;
                    }
                    _ => return None,
                }
            }
        }
        Some(Named { name, args })
    }

    /// One argument: read as what it is where it ends at a `,` or a `)`, else kept as written.
    fn arg(&mut self) -> Option<Arg> {
        self.space();
        let start = self.i;
        if let Some(arg) = self.known() {
            if matches!(self.peek(), Some(b',' | b')')) {
                return Some(arg);
            }
        }
        self.i = start;
        self.raw().map(Arg::Other)
    }

    fn known(&mut self) -> Option<Arg> {
        match self.peek()? {
            b'\'' => {
                let text = self.quoted(b'\'')?;
                if self.peek() != Some(b'=') {
                    return Some(Arg::Text(text));
                }
                self.i += 1;
                self.space();
                Some(Arg::Label(text, self.number()?.parse().ok()?))
            }
            c if c.is_ascii_digit() || c == b'-' => self.number().map(Arg::Number),
            _ => {
                let mut name = self.name()?;
                // A JSON type's path, which only ever names a member. A part may be empty or open
                // with a digit, as in `a.1`, which a name written before member names with a dot
                // were quoted still holds.
                let mut path = false;
                while self.b.get(self.i) == Some(&b'.') {
                    self.i += 1;
                    let part = match self.b.get(self.i) {
                        Some(&quote @ (b'`' | b'"')) => self.quoted(quote)?,
                        _ => {
                            let start = self.i;
                            while self.b.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                                self.i += 1;
                            }
                            self.text[start..self.i].to_string()
                        }
                    };
                    name = format!("{name}.{part}");
                    path = true;
                }
                match self.peek() {
                    // `name Type`: a member.
                    Some(c) if c.is_ascii_alphabetic() || matches!(c, b'_' | b'`' | b'"') => Some(Arg::Member(name, self.named()?)),
                    _ if path => None,
                    _ => self.arguments(name).map(Arg::Type),
                }
            }
        }
    }

    /// The text up to the `,` or `)` that ends an argument, past its own parentheses and strings.
    fn raw(&mut self) -> Option<String> {
        let start = self.i;
        let mut depth = 0usize;
        loop {
            match *self.b.get(self.i)? {
                quote @ (b'\'' | b'`' | b'"') => {
                    self.quoted(quote)?;
                }
                b'(' => {
                    depth += 1;
                    self.i += 1;
                }
                b')' if depth > 0 => {
                    depth -= 1;
                    self.i += 1;
                }
                b',' | b')' if depth == 0 => break,
                _ => self.i += 1,
            }
        }
        let text = self.text[start..self.i].trim();
        (!text.is_empty()).then(|| text.to_string())
    }
}

/// A string as ClickHouse writes one: in single quotes, escaped as [`quoted_in`] says.
pub fn quoted(text: &str) -> String {
    quoted_in(text, '\'')
}

/// Text between `quote`s as ClickHouse writes it: the quote, a backslash, and each character the
/// server writes an escape for (NUL, backspace, tab, newline, form feed and carriage return)
/// escaped, so that a type's name stays on one line.
fn quoted_in(text: &str, quote: char) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\0' => out.push_str("\\0"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// The words ClickHouse 26.8 writes in backquotes, in any case, though each is letters alone: NULL,
/// which is no name in SQL, and the keywords a query would read as a clause or its modifier.
const QUOTED_WORDS: [&str; 7] = ["null", "all", "distinct", "table", "select", "from", "values"];

/// A member's name: as it is where it reads as a name, else in backquotes, as the server writes it.
/// A dot is quoted too: a tuple's member is one name, and only a JSON type reads a bare `a.b` as a
/// path, which the server also writes in backquotes.
fn member(name: &str) -> String {
    let plain = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !QUOTED_WORDS.iter().any(|word| name.eq_ignore_ascii_case(word));
    if plain {
        name.to_string()
    } else {
        quoted_in(name, '`')
    }
}

/// The type on one line, as ClickHouse names it beside a result's rows: `DateTime64(3, 'UTC')`.
impl std::fmt::Display for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)?;
        if self.args.is_empty() {
            // A tuple of no elements keeps its parentheses, which tell it from a name alone.
            return if self.name == "Tuple" { f.write_str("()") } else { Ok(()) };
        }
        f.write_str("(")?;
        for (k, arg) in self.args.iter().enumerate() {
            if k > 0 {
                f.write_str(", ")?;
            }
            match arg {
                Arg::Type(t) => write!(f, "{t}")?,
                Arg::Member(name, t) => write!(f, "{} {t}", member(name))?,
                Arg::Number(n) => f.write_str(n)?,
                Arg::Text(text) => f.write_str(&quoted(text))?,
                Arg::Label(label, number) => write!(f, "{} = {number}", quoted(label))?,
                Arg::Other(text) => f.write_str(text)?,
            }
        }
        f.write_str(")")
    }
}

impl Named {
    /// The type inside the wrappers that change no value's kind: `Nullable` and `LowCardinality`.
    pub fn bare(&self) -> &Named {
        match (self.name.as_str(), self.args.as_slice()) {
            ("Nullable" | "LowCardinality", [Arg::Type(inner)]) => inner.bare(),
            _ => self,
        }
    }

    /// Whether the type is `name`, or holds a type of that name in its arguments.
    pub fn holds(&self, name: &str) -> bool {
        self.name == name || self.args.iter().any(|a| matches!(a, Arg::Type(t) | Arg::Member(_, t) if t.holds(name)))
    }

    /// Whether the type is a number's: an integer, a float or a decimal.
    pub fn is_number(&self) -> bool {
        let name = self.bare().name.as_str();
        integer(name).is_some() || matches!(name, "Float32" | "Float64" | "BFloat16") || name.starts_with("Decimal")
    }

    fn types(&self) -> Option<Vec<&Named>> {
        self.args.iter().map(|a| if let Arg::Type(t) = a { Some(t) } else { None }).collect()
    }

    fn number(&self, at: usize) -> Option<u32> {
        match self.args.get(at)? {
            Arg::Number(n) => n.parse().ok(),
            _ => None,
        }
    }
}

/// A type as a column's values are written: without the names that change no value. A
/// `LowCardinality` is its type, a `SimpleAggregateFunction` the type it aggregates, and `Nested`
/// and the geometric types are the arrays and tuples they stand for.
pub fn plain(t: &Named) -> Named {
    let args = |args: &[Arg]| -> Vec<Arg> {
        args.iter()
            .map(|a| match a {
                Arg::Type(t) => Arg::Type(plain(t)),
                Arg::Member(name, t) => Arg::Member(name.clone(), plain(t)),
                other => other.clone(),
            })
            .collect()
    };
    match (t.name.as_str(), t.args.as_slice()) {
        ("LowCardinality", [Arg::Type(inner)]) | ("SimpleAggregateFunction", [_, Arg::Type(inner)]) => plain(inner),
        ("Nested", members) => Named { name: "Array".into(), args: vec![Arg::Type(Named { name: "Tuple".into(), args: args(members) })] },
        (name, []) => geometry(name).and_then(parse).unwrap_or_else(|| t.clone()),
        _ => Named { name: t.name.clone(), args: args(&t.args) },
    }
}

/// A float's bits of a whole number it holds exactly, by its name.
fn float_bits(name: &str) -> Option<u32> {
    Some(match name {
        "BFloat16" => 8,
        "Float32" => 24,
        "Float64" => 53,
        _ => return None,
    })
}

/// A decimal's digits, and those of them after the point.
fn decimal_digits(t: &Named) -> Option<(u32, u32)> {
    Some(match t.name.as_str() {
        "Decimal" => (t.number(0).unwrap_or(10), t.number(1).unwrap_or(0)),
        "Decimal32" => (9, t.number(0).unwrap_or(0)),
        "Decimal64" => (18, t.number(0).unwrap_or(0)),
        "Decimal128" => (38, t.number(0).unwrap_or(0)),
        "Decimal256" => (76, t.number(0).unwrap_or(0)),
        _ => return None,
    })
}

/// Whether a column of the type `column` keeps every value of the type `from` as it is.
///
/// ClickHouse converts what a statement writes to the column's type, and where the column cannot
/// hold the value it changes it and raises no error: 300 wraps into a `UInt8` as 44, the text
/// `2` becomes an enum's second label, a NULL the default of a column that takes none, and a
/// named tuple's members go to the column's by their names. The types are too many to say of each
/// pair what is lost, so only what is known to lose nothing is kept:
///
/// - the column's own type, a time zone aside, which changes no instant;
/// - a value that is never NULL in a `Nullable` column, and a member's own type in a `Variant`,
///   but a text in a `Variant` of more than text, which the server reads as any member it can;
/// - a whole number in a column of whole numbers that holds its whole range, or of floats that
///   hold each of its values exactly, a float in a wider float, a decimal in one with no fewer
///   digits either side of the point, or with as many after it in a storage as wide, and an enum
///   in one that has each of its labels at the same number;
/// - a whole number in a decimal with as many digits before the point as its furthest value has;
/// - a `Bool` in a column of whole numbers, a `DateTime` in a `DateTime64`, a `DateTime64` in
///   one of a finer tick short of nanoseconds, whose range is narrower, and a `Date` in a
///   `Date32`, each of which the wider type holds as it is;
/// - any value in a `Dynamic`, which holds each as the type it has;
/// - an array, a tuple or a map whose elements are each kept, a tuple's names the column's own
///   where both name them.
pub fn kept(from: &Named, column: &Named) -> bool {
    keeps(&plain(column), &plain(from))
}

/// Whether a column of the type `column` holds NULL.
pub fn takes_null(column: &Named) -> bool {
    matches!(plain(column).name.as_str(), "Nullable" | "Variant" | "Dynamic")
}

/// `t` with NULL among its values: `Nullable(t)`, inside a `LowCardinality` where `t` is one.
/// `None` where `t` holds NULL already, or where no `Nullable` may hold it: an array, a map, a
/// tuple and the geometric types that are sugar for them, a variant, a JSON value, an aggregate's
/// state.
pub fn or_null(t: &Named) -> Option<Named> {
    if takes_null(t) {
        return None;
    }
    let wrap = |name: &str, inner: Named| Named { name: name.into(), args: vec![Arg::Type(inner)] };
    match (t.name.as_str(), t.args.as_slice()) {
        ("LowCardinality", [Arg::Type(inner)]) => Some(wrap("LowCardinality", or_null(inner)?)),
        ("Array" | "Map" | "Tuple" | "Nested" | "Point" | "Ring" | "LineString" | "MultiLineString" | "Polygon" | "MultiPolygon" | "Geometry" | "Variant" | "Dynamic" | "JSON" | "Object" | "AggregateFunction" | "SimpleAggregateFunction" | "LowCardinality" | "Nullable", _) => None,
        _ => Some(wrap("Nullable", t.clone())),
    }
}

/// `t` without the `Nullable` it is, inside a `LowCardinality` or not: the type a column typed `t`
/// comes back as where what the type check read as NULL is a value ([`or_null`]). `None` where `t`
/// is no `Nullable`.
pub fn without_null(t: &Named) -> Option<Named> {
    match (t.name.as_str(), t.args.as_slice()) {
        ("Nullable", [Arg::Type(inner)]) => Some(inner.clone()),
        ("LowCardinality", [Arg::Type(inner)]) => Some(Named { name: "LowCardinality".into(), args: vec![Arg::Type(without_null(inner)?)] }),
        _ => None,
    }
}

/// The type of `t`'s values that are no NULL, where it has NULL.
pub fn never_null(t: &Named) -> Option<Named> {
    let t = plain(t);
    match (t.name.as_str(), t.args.as_slice()) {
        ("Nullable", [Arg::Type(inner)]) => Some(inner.clone()),
        _ => None,
    }
}

/// Whether a value of the type `value` is a number of the kind a column of the type `column`
/// holds: both whole numbers, both floats, or both decimals, a NULL either may be aside. What
/// ClickHouse's arithmetic computes from numbers of a column's kind is such a number, of a wider
/// type: a sum, a product, a difference.
pub fn of_one_arithmetic(value: &Named, column: &Named) -> bool {
    let kind = |t: &Named| {
        let t = plain(t);
        let bare = t.bare();
        if integer(&bare.name).is_some() {
            Some("whole")
        } else if float_bits(&bare.name).is_some() {
            Some("float")
        } else {
            decimal_digits(bare).map(|_| "decimal")
        }
    };
    kind(value).is_some() && kind(value) == kind(column)
}

/// Whether a column of the type `column` keeps each of `texts` as it is: an enum that has each
/// as a label. ClickHouse reads a text written to an enum as the label it is, and only a text
/// that is no label as a label's number.
pub fn labelled(texts: &[String], column: &Named) -> bool {
    let column = plain(column);
    let to = column.bare();
    matches!(to.name.as_str(), "Enum8" | "Enum16") && texts.iter().all(|text| to.args.iter().any(|a| matches!(a, Arg::Label(label, _) if label == text)))
}

fn keeps(to: &Named, from: &Named) -> bool {
    // A Dynamic holds a value of any type as that type, a NULL included, and nothing has the
    // type Nothing but the NULL of a `Nullable(Nothing)` and the elements of an empty array.
    if to.name == "Dynamic" || from.name == "Nothing" {
        return true;
    }
    let inner = |t: &'_ Named| -> Option<Named> {
        match (t.name.as_str(), t.args.as_slice()) {
            ("Nullable", [Arg::Type(inner)]) => Some(inner.clone()),
            _ => None,
        }
    };
    match (inner(from), inner(to)) {
        (Some(from), Some(to)) => return keeps(&to, &from),
        (None, Some(to)) => return keeps(&to, from),
        // A Variant holds NULL with no Nullable around it.
        (Some(from), None) => return to.name == "Variant" && keeps(to, &from),
        (None, None) => {}
    }
    if to == from {
        return true;
    }
    if to.name == "Variant" {
        // A text written to a Variant is read as whichever of its types the text reads as (the
        // server's cast_string_to_variant_use_inference), so only a Variant of text alone keeps one.
        let members = to.args.iter().filter(|a| matches!(a, Arg::Type(_))).count();
        let text = matches!(from.name.as_str(), "String" | "FixedString");
        return (!text || members == 1) && to.args.iter().any(|a| matches!(a, Arg::Type(member) if member == from));
    }
    if let (Some((bits, unsigned)), Some((into, into_unsigned))) = (integer(&from.name), integer(&to.name)) {
        return if unsigned == into_unsigned { bits <= into } else { unsigned && bits < into };
    }
    if let (Some(bits), Some(into)) = (float_bits(&from.name), float_bits(&to.name)) {
        return bits <= into;
    }
    // A whole number in a float that holds every one of its width exactly: a signed one's
    // furthest value is a power of two, which a float holds whatever its size.
    if let (Some((bits, unsigned)), Some(into)) = (integer(&from.name), float_bits(&to.name)) {
        return bits - u32::from(!unsigned) <= into;
    }
    // A whole number in a decimal with as many digits before the point as its furthest value has.
    if let (Some((bits, unsigned)), Some((into, into_scale))) = (integer(&from.name), decimal_digits(to)) {
        let digits = match (bits - u32::from(!unsigned), unsigned) {
            (8 | 7, _) => 3,
            (16 | 15, _) => 5,
            (32 | 31, _) => 10,
            (64, _) => 20,
            (63, _) => 19,
            (128 | 127, _) => 39,
            (256, _) => 78,
            _ => 77,
        };
        return digits <= into - into_scale.min(into);
    }
    if let (Some((digits, scale)), Some((into, into_scale))) = (decimal_digits(from), decimal_digits(to)) {
        // A decimal is stored as a whole number of 32, 64, 128 or 256 bits. With the same digits
        // after the point in a storage as wide, the stored number is the same one: ClickHouse's
        // own arithmetic gives the sum of two `Decimal(12, 2)` its storage's digits, `Decimal(18, 2)`.
        let stored = |digits: u32| match digits {
            0..=9 => 32,
            10..=18 => 64,
            19..=38 => 128,
            _ => 256,
        };
        return scale <= into_scale && (digits - scale.min(digits) <= into - into_scale.min(into) || (scale == into_scale && stored(digits) == stored(into)));
    }
    let labels = |t: &'_ Named| -> Vec<(String, i64)> { t.args.iter().filter_map(|a| if let Arg::Label(label, n) = a { Some((label.clone(), *n)) } else { None }).collect() };
    match (from.name.as_str(), to.name.as_str()) {
        ("Enum8" | "Enum16", "Enum8" | "Enum16") => {
            let into = labels(to);
            labels(from).iter().all(|label| into.contains(label))
        }
        ("DateTime", "DateTime") => true,
        // A tick of a coarser clock is a whole number of a finer one's. A clock of nanoseconds
        // ends in 2262, before the others' 2299, and an instant past its end wraps with no error.
        ("DateTime64", "DateTime64") => {
            let (ticks, into) = (from.number(0).unwrap_or(3), to.number(0).unwrap_or(3));
            ticks == into || (ticks < into && into < 9)
        }
        // A second is a tick of any finer clock, and a day of the narrower calendar one of the
        // wider: both of the wider types reach further back and further on.
        ("DateTime", "DateTime64") | ("Date", "Date32") => true,
        // True and false are 1 and 0, which every whole number holds.
        ("Bool", into) => integer(into).is_some(),
        ("Array", "Array") | ("Map", "Map") | ("Tuple", "Tuple") => {
            let parts = |t: &'_ Named| -> Option<Vec<(Option<String>, Named)>> {
                t.args
                    .iter()
                    .map(|a| match a {
                        Arg::Type(t) => Some((None, t.clone())),
                        Arg::Member(name, t) => Some((Some(name.clone()), t.clone())),
                        _ => None,
                    })
                    .collect()
            };
            let (Some(held), Some(into)) = (parts(from), parts(to)) else { return false };
            held.len() == into.len() && held.iter().zip(&into).all(|((name, held), (into_name, into))| (name.is_none() || into_name.is_none() || name == into_name) && keeps(into, held))
        }
        _ => false,
    }
}

/// An integer type's width and whether it is unsigned, by its name.
fn integer(name: &str) -> Option<(u32, bool)> {
    let (digits, unsigned) = match name.strip_prefix("UInt") {
        Some(digits) => (digits, true),
        None => (name.strip_prefix("Int")?, false),
    };
    matches!(digits, "8" | "16" | "32" | "64" | "128" | "256").then(|| (digits.parse().expect("a width"), unsigned))
}

/// What the geometric types are sugar for, each by its name.
fn geometry(name: &str) -> Option<&'static str> {
    Some(match name {
        "Point" => "Tuple(Float64, Float64)",
        "Ring" | "LineString" => "Array(Tuple(Float64, Float64))",
        "Polygon" | "MultiLineString" => "Array(Array(Tuple(Float64, Float64)))",
        "MultiPolygon" => "Array(Array(Array(Tuple(Float64, Float64))))",
        _ => return None,
    })
}

fn text(size: Option<Size>) -> Type {
    Type::new(Kind::Text(TextType { encoding: Some("UTF-8".into()), ill_formed: true, size, ..TextType::default() }))
}

fn float(exponent_bits: u32, mantissa_bits: u32) -> Type {
    Type::new(Kind::Float(FloatType { exponent_bits, mantissa_bits, infinity: true, nan: true, ..FloatType::default() }))
}

/// The smallest step of a time with `scale` digits after the second, in lowest terms.
fn tick(scale: u32) -> String {
    if scale == 0 {
        "1".into()
    } else {
        format!("1/{}", 10u64.pow(scale.min(9)))
    }
}

/// The slot a value of the type fills, as a statement returns one: its type descriptor, and whether
/// it may be NULL.
pub fn slot(t: &Named) -> Result<Slot, Unread> {
    read(t, false)
}

/// The slot a parameter of the type fills. It differs from a returned value's in a decimal's
/// precision alone: the server reads a parameter's text against the precision its type names.
pub fn parameter(t: &Named) -> Result<Slot, Unread> {
    read(t, true)
}

fn read(t: &Named, written: bool) -> Result<Slot, Unread> {
    let slot = |t: &Named| read(t, written);
    let unread = || Unread(t.name.clone());
    let name = t.name.as_str();
    if let Some((bits, unsigned)) = integer(name) {
        let ty = if unsigned { Type::unsigned(bits) } else { Type::integer(bits) };
        return Ok(Slot::non_null(ty.named(name)));
    }
    if let Some(sugar) = geometry(name) {
        let inner = slot(&parse(sugar).expect("a type's name"))?;
        return Ok(Slot::non_null(inner.ty.named(name)));
    }
    let ty = match name {
        "Nullable" => {
            let [Arg::Type(inner)] = t.args.as_slice() else { return Err(unread()) };
            return Ok(Slot::nullable(slot(inner)?.ty));
        }
        "LowCardinality" => {
            let [Arg::Type(inner)] = t.args.as_slice() else { return Err(unread()) };
            return slot(inner);
        }
        // What an aggregate function of the simple kind keeps is a value of its argument's type.
        "SimpleAggregateFunction" => {
            let [_, Arg::Type(inner)] = t.args.as_slice() else { return Err(unread()) };
            return slot(inner);
        }
        // The type of a NULL alone, and of the elements of an array that has none.
        "Nothing" => return Ok(Slot::nullable(Type::null())),
        // A Variant holds a value of one of its types, or NULL.
        "Variant" => {
            let members = t.types().ok_or_else(unread)?.into_iter().map(|m| slot(m).map(|s| s.ty)).collect::<Result<Vec<_>, _>>()?;
            return Ok(Slot::nullable(Type::union(members)));
        }
        "Bool" => Type::boolean(),
        "Float32" => float(8, 23),
        "Float64" => float(11, 52),
        "BFloat16" => float(8, 7),
        "Decimal" => decimal(t.number(0).ok_or_else(unread)?, t.number(1).unwrap_or(0), written),
        "Decimal32" => decimal(9, t.number(0).ok_or_else(unread)?, written),
        "Decimal64" => decimal(18, t.number(0).ok_or_else(unread)?, written),
        "Decimal128" => decimal(38, t.number(0).ok_or_else(unread)?, written),
        "Decimal256" => decimal(76, t.number(0).ok_or_else(unread)?, written),
        "String" => text(None),
        "FixedString" => text(Some(Size { unit: Some(SizeUnit::Byte), exact: Some(u64::from(t.number(0).ok_or_else(unread)?)), ..Size::default() })),
        "UUID" => Type::uuid(),
        "IPv4" => Type::new(Kind::Text(TextType { format: Some("ipv4".into()), ..TextType::default() })),
        "IPv6" => Type::new(Kind::Text(TextType { format: Some("ipv6".into()), ..TextType::default() })),
        "Date" => Type::new(Kind::Date(DateType { bounds: Bounds::between("1970-01-01", "2149-06-06"), infinity: false })),
        "Date32" => Type::new(Kind::Date(DateType { bounds: Bounds::between("1900-01-01", "2299-12-31"), infinity: false })),
        "DateTime" => Type::new(Kind::Instant(InstantType { tick: "1".into(), bounds: Bounds::between("1970-01-01T00:00:00Z", "2106-02-07T06:28:15Z"), infinity: false })),
        "DateTime64" => Type::new(Kind::Instant(InstantType { tick: tick(t.number(0).ok_or_else(unread)?), ..InstantType::default() })),
        "Enum8" | "Enum16" => {
            let labels: Option<Vec<String>> = t.args.iter().map(|a| if let Arg::Label(label, _) = a { Some(label.clone()) } else { None }).collect();
            Type::text_of(labels.filter(|l| !l.is_empty()).ok_or_else(unread)?)
        }
        "Array" => {
            let [Arg::Type(element)] = t.args.as_slice() else { return Err(unread()) };
            return Ok(Slot::non_null(Type::array(slot(element)?)));
        }
        "Tuple" => return Ok(Slot::non_null(tuple(t, written)?)),
        // A Nested column is an array of its members' tuples.
        "Nested" => Type::array(Slot::non_null(tuple(t, written)?)),
        // A map's keys may repeat, so it is its pairs in order.
        "Map" => {
            let [Arg::Type(key), Arg::Type(value)] = t.args.as_slice() else { return Err(unread()) };
            let (key, value) = (slot(key)?, slot(value)?);
            Type::array(Slot::non_null(Type::structure(vec![Field::new("key", key.ty, key.nullable), Field::new("value", value.ty, value.nullable)])))
        }
        _ => return Err(unread()),
    };
    Ok(Slot::non_null(ty.named(name)))
}

/// A decimal's type. A parameter's text is read against the precision its type names. A value a
/// statement returns is bound by the integer it is stored in alone, which arithmetic is checked
/// against: a Decimal(18, 6) holds 8999999999999.999991, of 19 digits, so its precision is the
/// most digits that integer has (of 32, 64, 128 or 256 bits).
fn decimal(precision: u32, scale: u32, written: bool) -> Type {
    let digits = match precision {
        _ if written => precision,
        0..=9 => 10,
        10..=18 => 19,
        19..=38 => 39,
        _ => 77,
    };
    Type::decimal(DecimalType { precision: Some(digits), min_scale: Some(scale as i32), max_scale: Some(scale as i32), ..DecimalType::default() })
}

/// A tuple's type: a struct where every element has a name, else a tuple of its elements in order.
fn tuple(t: &Named, written: bool) -> Result<Type, Unread> {
    let slot = |t: &Named| read(t, written);
    let unread = || Unread(t.name.clone());
    // A tuple with no elements is written as no bytes at all, so a result of such columns alone
    // does not say how many rows it has.
    if t.args.is_empty() {
        return Err(Unread(format!("{} with no elements", t.name)));
    }
    if t.args.iter().all(|a| matches!(a, Arg::Member(..))) {
        let fields = t.args.iter().map(|a| {
            let Arg::Member(name, ty) = a else { unreachable!("every argument is a member") };
            slot(ty).map(|s| Field::new(name.clone(), s.ty, s.nullable))
        });
        return Ok(Type::structure(fields.collect::<Result<Vec<_>, _>>()?));
    }
    let elements = t.types().ok_or_else(unread)?.into_iter().map(slot).collect::<Result<Vec<_>, _>>()?;
    Ok(Type::new(Kind::Tuple(TupleType { elements, ..TupleType::default() })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn typed(name: &str) -> serde_json::Value {
        serde_json::to_value(slot(&parse(name).expect(name)).expect(name)).unwrap()
    }

    #[test]
    fn a_column_keeps_its_own_type_and_what_is_known_to_lose_nothing() {
        let kept = |from: &str, to: &str| super::kept(&parse(from).unwrap(), &parse(to).unwrap());
        let held: &[(&str, &[&str])] = &[
            // The column's own type, under the names that change no value, and a time zone aside.
            ("UInt8", &["UInt8", "LowCardinality(UInt8)", "Nullable(UInt8)", "LowCardinality(Nullable(UInt8))", "SimpleAggregateFunction(max, UInt8)"]),
            ("String", &["String", "LowCardinality(String)", "Nullable(String)"]),
            ("Nullable(String)", &["Nullable(String)", "LowCardinality(Nullable(String))"]),
            ("DateTime", &["DateTime('UTC')"]),
            ("DateTime64(3, 'UTC')", &["DateTime64(3)", "DateTime64(3, 'Europe/Berlin')", "DateTime64(6)", "DateTime64(8, 'UTC')"]),
            ("DateTime64(9)", &["DateTime64(9, 'UTC')"]),
            ("Decimal(9, 2)", &["Decimal32(2)"]),
            ("Tuple(Float64, Float64)", &["Point"]),
            ("Array(Tuple(a UInt8, b String))", &["Nested(a UInt8, b String)"]),
            ("FixedString(2)", &["FixedString(2)"]),
            ("JSON", &["JSON"]),
            // A whole number where the column holds its whole range, a float in a wider one, and a decimal with room either side of the point.
            ("UInt8", &["UInt16", "UInt64", "UInt256", "Int16", "Int64"]),
            ("Int8", &["Int16", "Int256"]),
            ("BFloat16", &["Float32", "Float64"]),
            ("Float32", &["Float64"]),
            ("Decimal(9, 2)", &["Decimal(18, 2)", "Decimal(18, 4)", "Decimal64(4)"]),
            // A decimal of as many digits after the point, in a storage as wide: what a sum of the column's own type is.
            ("Decimal(18, 2)", &["Decimal(12, 2)", "Decimal64(2)"]),
            ("Decimal(9, 2)", &["Decimal(5, 2)"]),
            // A whole number in a decimal with the digits for its furthest value.
            ("UInt8", &["Decimal(9, 0)", "Decimal(5, 2)"]),
            ("UInt32", &["Decimal(18, 4)", "Decimal(12, 2)"]),
            ("Int64", &["Decimal(38, 2)", "Decimal(19, 0)"]),
            ("UInt64", &["Decimal(38, 18)"]),
            // Any value in a Dynamic, and a NULL or an empty array of no type where one of a type goes.
            ("UInt64", &["Dynamic", "Dynamic(max_types=8)"]),
            ("Nullable(String)", &["Dynamic"]),
            ("Array(Tuple(UInt8, String))", &["Dynamic", "Array(Dynamic)"]),
            ("Nullable(Nothing)", &["Nullable(String)", "Variant(UInt64, String)"]),
            ("Array(Nothing)", &["Array(String)", "Array(Nullable(UInt8))"]),
            // A whole number in a float that holds each of its values exactly.
            ("UInt8", &["BFloat16", "Float32", "Float64"]),
            ("Int16", &["Float32", "Float64"]),
            ("UInt32", &["Float64", "Nullable(Float64)"]),
            ("Int32", &["Float64"]),
            // True and false in a whole number, a second in a finer clock, a day in the wider calendar.
            ("Bool", &["UInt8", "Int8", "UInt64", "Nullable(UInt8)"]),
            ("DateTime", &["DateTime64(3)", "DateTime64(3, 'UTC')", "DateTime64(0)", "DateTime64(9)"]),
            ("DateTime('Asia/Tokyo')", &["DateTime64(3, 'UTC')"]),
            ("Date", &["Date32", "Nullable(Date32)"]),
            // An enum whose labels the column has, each at its number.
            ("Enum8('a' = 1)", &["Enum8('a' = 1, 'b' = 2)", "Enum16('a' = 1, 'b' = 2)"]),
            // A member's own type in a Variant, and a NULL.
            ("UInt64", &["Variant(UInt64, String)", "Variant(String, LowCardinality(UInt64))"]),
            ("Nullable(UInt64)", &["Variant(UInt64, String)"]),
            ("String", &["Variant(String)"]),
            ("Array(String)", &["Array(Variant(String))"]),
            // Elements kept each in its place, and a tuple's names where both sides name them.
            ("Array(UInt8)", &["Array(UInt64)", "Array(Nullable(UInt8))"]),
            ("Tuple(a UInt8, b String)", &["Tuple(a UInt16, b String)", "Tuple(UInt8, String)"]),
            ("Tuple(UInt8, String)", &["Tuple(a UInt8, b String)"]),
            ("Map(String, UInt8)", &["Map(LowCardinality(String), Nullable(UInt8))"]),
        ];
        for (from, columns) in held {
            for to in *columns {
                assert!(kept(from, to), "{from} into {to}");
            }
        }
        // None of these is kept. ClickHouse 26.9 writes most of them with no error, and the column
        // holds another value: a number wrapped, cut or rounded, a text read as what the column
        // makes of it, a NULL become a default, an instant's digits or its years lost, a tuple's
        // members moved. The rest it refuses only as the statement runs, or keeps by a rule that is
        // not written down here.
        let changed: &[(&str, &[&str])] = &[
            ("UInt64", &["UInt8", "Int64", "Float64", "Bool", "Date", "DateTime", "DateTime64(3)", "IPv4", "Time", "Variant(UInt8, String)", "String", "Decimal(18, 0)", "Decimal(38, 20)"]),
            ("Int8", &["UInt8", "UInt64"]),
            ("UInt8", &["Int8", "Bool", "Date", "Variant(UInt64, String)", "Decimal(4, 2)"]),
            ("UInt16", &["BFloat16"]),
            ("UInt32", &["Float32", "Decimal(9, 0)", "Decimal(12, 4)"]),
            ("Int64", &["Float64", "Decimal(18, 0)"]),
            ("Nullable(Nothing)", &["String", "UInt8"]),
            ("Float64", &["Float32", "Int32", "Decimal(9, 2)"]),
            ("Decimal(18, 4)", &["Decimal(18, 2)", "Decimal(9, 4)", "Decimal(12, 2)", "Float64"]),
            ("Decimal(38, 2)", &["Decimal(18, 2)", "Decimal(12, 2)"]),
            // A text in a Variant of more than text is stored as the member its text reads as: 123 as a number.
            ("String", &["UInt8", "Date", "Array(UInt8)", "Enum8('a' = 1, 'b' = 2)", "FixedString(2)", "UUID", "JSON", "Variant(UInt8, Date)", "Variant(UInt64, String)"]),
            ("Nullable(String)", &["Variant(UInt64, String)"]),
            ("Array(String)", &["Array(Variant(String, Date))"]),
            ("Nullable(UInt8)", &["UInt8", "UInt64"]),
            ("Bool", &["Date", "Float64", "String"]),
            ("Date", &["BFloat16", "UInt16", "DateTime", "DateTime64(3)"]),
            ("Date32", &["Date", "DateTime64(9)"]),
            ("DateTime", &["Date", "Date32"]),
            ("DateTime64(6)", &["DateTime64(3)", "DateTime64(9)", "DateTime"]),
            ("Enum8('a' = 1)", &["Enum8('a' = 2)", "Enum8('b' = 1)", "UInt8"]),
            ("Enum16('a' = 1000)", &["UInt8"]),
            ("IPv6", &["IPv4"]),
            ("FixedString(2)", &["FixedString(4)", "String"]),
            ("JSON", &["JSON(max_dynamic_paths = 8)"]),
            ("Array(Array(Float64))", &["Array(Array(Float32))"]),
            ("Array(Nullable(UInt8))", &["Array(UInt8)"]),
            ("Tuple(a UInt8, b UInt8)", &["Tuple(b UInt8, a UInt8)", "Tuple(a UInt8)"]),
            ("Map(String, UInt64)", &["Map(String, UInt8)"]),
        ];
        for (from, columns) in changed {
            for to in *columns {
                assert!(!kept(from, to), "{from} into {to}");
            }
        }
    }

    #[test]
    fn a_type_is_told_by_its_null_its_kind_of_number_and_its_labels() {
        assert!(super::takes_null(&parse("LowCardinality(Nullable(String))").unwrap()) && super::takes_null(&parse("Variant(UInt8, String)").unwrap()) && !super::takes_null(&parse("LowCardinality(String)").unwrap()));
        let never_null = |t: &str| super::never_null(&parse(t).unwrap()).map(|t| t.to_string());
        assert_eq!((never_null("LowCardinality(Nullable(UInt8))").as_deref(), never_null("Nullable(Nothing)").as_deref(), never_null("String")), (Some("UInt8"), Some("Nothing"), None));
        let arithmetic = |value: &str, column: &str| super::of_one_arithmetic(&parse(value).unwrap(), &parse(column).unwrap());
        assert!(arithmetic("UInt64", "UInt32") && arithmetic("Int64", "LowCardinality(UInt8)") && arithmetic("Nullable(UInt16)", "Nullable(UInt8)") && arithmetic("Float64", "Float32") && arithmetic("Decimal(18, 4)", "Decimal(12, 2)"));
        // A float is no whole number and no decimal, and a text, a day and an array are no numbers.
        for (value, column) in [("Float64", "UInt8"), ("Float64", "Decimal(12, 2)"), ("UInt64", "Float64"), ("String", "UInt8"), ("Int32", "Date"), ("Int64", "Variant(UInt64, String)"), ("Array(UInt16)", "Array(UInt8)"), ("Bool", "UInt8")] {
            assert!(!arithmetic(value, column), "{value} into {column}");
        }
        let labelled = |texts: &[&str], to: &str| super::labelled(&texts.iter().map(|text| text.to_string()).collect::<Vec<_>>(), &parse(to).unwrap());
        assert!(labelled(&["new", "paid"], "Enum8('new' = 1, 'paid' = 2)") && labelled(&["paid"], "LowCardinality(Nullable(Enum16('new' = 1, 'paid' = 2)))"));
        // A text that is no label is read as a label's number where it is one, and no other type has labels.
        assert!(!labelled(&["paid", "2"], "Enum8('new' = 1, 'paid' = 2)") && !labelled(&["new"], "String") && !labelled(&["New"], "Enum8('new' = 1)"));
    }

    #[test]
    fn a_name_reads_into_its_parts_and_writes_back_on_one_line() {
        for name in [
            "UInt64",
            "Nullable(String)",
            "Decimal(18, 4)",
            "DateTime64(3, 'UTC')",
            "DateTime('America/New_York')",
            "Enum8('admin' = 1, 'it\\'s' = -2)",
            "Array(Nullable(UInt8))",
            "Tuple(UInt8, String)",
            "Tuple(n UInt8, s Nullable(String))",
            "Tuple(`a b` UInt8)",
            "Tuple(`a.b` UInt8, b String)",
            "Nested(`a.b` UInt8, `select` String)",
            "Tuple(`NULL` UInt8, `Values` String)",
            "Tuple(`a\\nb` UInt8)",
            "Enum8('a\\nb' = 1, 'c\\td' = 2, 'e\\rf' = 3, 'g\\0h' = 4, 'i\\bj' = 5, 'k\\fl' = 6)",
            "Tuple()",
            "Map(String, Array(UInt8))",
            "LowCardinality(Nullable(String))",
            "Variant(String, UInt8)",
            "AggregateFunction(quantiles(0.5, 0.9), UInt64)",
            "SimpleAggregateFunction(sum, UInt64)",
            "JSON(`a.b` UInt32, max_dynamic_paths = 8, SKIP c.d)",
            "Nested(a UInt8, b String)",
        ] {
            assert_eq!(parse(name).expect(name).to_string(), name);
        }
        // As a describe writes a tuple with names: a member a line.
        assert_eq!(parse("Tuple(\n    x Float64,\n    y Tuple(\n        z String))").unwrap().to_string(), "Tuple(x Float64, y Tuple(z String))");
        assert_eq!(parse("Decimal(18,4)").unwrap().to_string(), "Decimal(18, 4)");
        assert_eq!(parse("UInt64 extra"), None);
        assert_eq!(parse("Array(String"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("Enum8('a' = 1)").unwrap().args, vec![Arg::Label("a".into(), 1)]);
        assert_eq!(parse("JSON(a.b UInt32)").unwrap().args, vec![Arg::Member("a.b".into(), parse("UInt32").unwrap())]);
        // A member with a dot as it was written bare before such names were quoted, which reads as the same member.
        assert_eq!(parse("Tuple(a.1 UInt8, a..b String, a. UInt8)").unwrap().to_string(), "Tuple(`a.1` UInt8, `a..b` String, `a.` UInt8)");
    }

    #[test]
    fn the_types_as_the_format_writes_them() {
        assert_eq!(typed("UInt8"), json!({"type": {"kind": "integer", "bits": 8, "unsigned": true, "label": "UInt8"}}));
        assert_eq!(typed("Int256"), json!({"type": {"kind": "integer", "bits": 256, "label": "Int256"}}));
        assert_eq!(typed("Nullable(Int64)"), json!({"type": {"kind": "integer", "bits": 64, "label": "Int64"}, "nullable": true}));
        assert_eq!(typed("LowCardinality(Nullable(String))"), json!({"type": {"kind": "text", "encoding": "UTF-8", "ill_formed": true, "label": "String"}, "nullable": true}));
        assert_eq!(typed("FixedString(4)"), json!({"type": {"kind": "text", "encoding": "UTF-8", "ill_formed": true, "size": {"unit": "byte", "exact": 4}, "label": "FixedString"}}));
        // A returned decimal has the digits its storage holds, and a parameter those its type names.
        assert_eq!(typed("Decimal(18, 4)"), json!({"type": {"kind": "decimal", "precision": 19, "min_scale": 4, "max_scale": 4, "label": "Decimal"}}));
        assert_eq!(typed("Decimal64(2)"), json!({"type": {"kind": "decimal", "precision": 19, "min_scale": 2, "max_scale": 2, "label": "Decimal64"}}));
        assert!(typed("Array(Decimal(9, 2))").to_string().contains("\"precision\":10"));
        assert_eq!(typed("Decimal(38, 2)")["type"]["precision"], json!(39));
        assert_eq!(typed("Decimal(76, 2)")["type"]["precision"], json!(77));
        let written = |name: &str| serde_json::to_value(parameter(&parse(name).expect(name)).expect(name)).unwrap();
        assert_eq!(written("Decimal(18, 4)")["type"]["precision"], json!(18));
        let nested = written("Tuple(a Decimal32(2), b Array(Decimal(38, 2)))").to_string();
        assert!(nested.contains("\"precision\":9") && nested.contains("\"precision\":38"), "{nested}");
        assert_eq!(typed("Float64"), json!({"type": {"kind": "float", "exponent_bits": 11, "mantissa_bits": 52, "infinity": true, "nan": true, "label": "Float64"}}));
        assert_eq!(typed("DateTime64(3, 'UTC')"), json!({"type": {"kind": "instant", "tick": "1/1000", "label": "DateTime64"}}));
        assert_eq!(typed("DateTime('Asia/Tokyo')"), json!({"type": {"kind": "instant", "tick": "1", "min": "1970-01-01T00:00:00Z", "max": "2106-02-07T06:28:15Z", "label": "DateTime"}}));
        assert_eq!(typed("Date"), json!({"type": {"kind": "date", "min": "1970-01-01", "max": "2149-06-06", "label": "Date"}}));
        assert_eq!(typed("Enum8('admin' = 1, 'member' = 2)"), json!({"type": {"kind": "enum", "type": {"kind": "text"}, "values": [{"value": "admin"}, {"value": "member"}], "label": "Enum8"}}));
        assert_eq!(typed("Array(Nullable(UInt8))"), json!({"type": {"kind": "array", "element": {"type": {"kind": "integer", "bits": 8, "unsigned": true, "label": "UInt8"}, "nullable": true}}}));
        assert_eq!(typed("Tuple(UInt8, Nullable(String))")["type"]["elements"][1]["nullable"], json!(true));
        assert_eq!(typed("Tuple(n UInt8, s String)")["type"]["fields"][1]["name"], json!("s"));
        assert_eq!(typed("Map(String, UInt8)")["type"]["element"]["type"]["fields"][0]["name"], json!("key"));
        assert_eq!(typed("Map(String, UInt8)")["type"]["label"], json!("Map"));
        assert_eq!(typed("Variant(String, UInt8)"), json!({"type": {"kind": "union", "members": [{"kind": "integer", "bits": 8, "unsigned": true, "label": "UInt8"}, {"kind": "text", "encoding": "UTF-8", "ill_formed": true, "label": "String"}]}, "nullable": true}));
        assert_eq!(typed("Nullable(Nothing)"), json!({"type": {"kind": "null"}, "nullable": true}));
        assert_eq!(typed("Point")["type"]["label"], json!("Point"));
        assert_eq!(typed("SimpleAggregateFunction(sum, UInt64)")["type"]["bits"], json!(64));
        assert_eq!(typed("IPv4"), json!({"type": {"kind": "text", "format": "ipv4", "label": "IPv4"}}));
    }

    #[test]
    fn a_type_the_run_time_does_not_read_is_refused_by_name() {
        for (name, refused) in [("JSON", "JSON"), ("Array(Dynamic)", "Dynamic"), ("AggregateFunction(sum, UInt64)", "AggregateFunction"), ("Tuple(a IntervalDay)", "IntervalDay"), ("Nullable(Time)", "Time"), ("Tuple()", "Tuple with no elements"), ("Array(Tuple())", "Tuple with no elements")] {
            assert_eq!(slot(&parse(name).unwrap()), Err(Unread(refused.into())));
        }
    }

    #[test]
    fn a_number_s_type_is_told_through_its_wrappers() {
        assert!(parse("Nullable(UInt64)").unwrap().is_number());
        assert!(parse("LowCardinality(Float32)").unwrap().is_number());
        assert!(parse("Decimal(9, 2)").unwrap().is_number());
        assert!(!parse("String").unwrap().is_number());
        assert!(!parse("Array(UInt8)").unwrap().is_number());
    }

    #[test]
    fn a_type_takes_null_inside_a_nullable_where_one_may_hold_it() {
        let or = |t: &str| or_null(&parse(t).unwrap()).map(|t| t.to_string());
        let without = |t: &str| without_null(&parse(t).unwrap()).map(|t| t.to_string());
        assert_eq!(or("String").as_deref(), Some("Nullable(String)"));
        assert_eq!(or("LowCardinality(String)").as_deref(), Some("LowCardinality(Nullable(String))"));
        assert_eq!((or("Nullable(UInt8)"), or("Array(UInt8)"), or("Tuple(UInt8)"), or("Point"), or("Map(String, UInt8)"), or("Dynamic")), (None, None, None, None, None, None));
        assert_eq!((without("Nullable(String)").as_deref(), without("LowCardinality(Nullable(String))").as_deref(), without("String")), (Some("String"), Some("LowCardinality(String)"), None));
    }
}
