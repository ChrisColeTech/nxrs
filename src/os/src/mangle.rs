//! The Itanium C++ ABI's mangled function names, read far enough to give a function's parameter types (A32-W7):
//! nested and template names, the substitution table, qualifiers, pointers, references, function and array types,
//! template arguments with literals. The SDK's names use nothing more; anything else is refused with its position.
//!
//! The same function is mangled differently by the 32-bit and the 64-bit SDK only in its builtin integer codes
//! (`size_t` is `j` there and `m` here, `int64_t` `x` and `l`). Builtins are never substitution candidates, so
//! folding those codes (`canonical`) gives both names one spelling; `ints` lists where each code sits.

/// A parameter's type, as far as the calling convention needs it.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    /// A builtin type by its code (`i`, `j`, `f`, `Dn`, ...).
    Builtin(String),
    Ptr(Box<Ty>),
    /// An lvalue or rvalue reference.
    Ref(Box<Ty>),
    /// A const (or volatile, restrict) qualified type.
    Const(Box<Ty>),
    /// A class or enum type by its qualified name, template arguments spelled (`nn::util::BitFlagSet<32,...>`).
    Named(String),
    Func,
    Array(Box<Ty>),
    MemberPtr,
    /// A template parameter or pack this reader does not resolve.
    Param,
}

impl Ty {
    /// The type under const qualifiers.
    pub fn bare(&self) -> &Ty {
        match self {
            Ty::Const(t) => t.bare(),
            t => t,
        }
    }
}

/// A function name read.
#[derive(Clone, Debug, PartialEq)]
pub struct Sig {
    /// The qualified name (`nn::fs::ReadFile`).
    pub name: String,
    pub params: Vec<Ty>,
    /// Byte offsets of the builtin integer codes (`i l x j m y`) in the mangled name.
    pub ints: Vec<usize>,
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
    subs: Vec<Ty>,
    targs: Vec<Ty>,
    ints: Vec<usize>,
}

type R<T> = Result<T, String>;

impl<'a> P<'a> {
    fn peek(&self) -> u8 {
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn peek2(&self) -> u8 {
        self.s.get(self.i + 1).copied().unwrap_or(0)
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == c {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn err<T>(&self, what: &str) -> R<T> {
        Err(format!("{what} at {}", self.i))
    }
    fn expect(&mut self, c: u8) -> R<()> {
        if self.eat(c) {
            Ok(())
        } else {
            self.err(&format!("expected '{}'", c as char))
        }
    }
    fn number(&mut self) -> R<usize> {
        let start = self.i;
        while self.peek().is_ascii_digit() {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .map_or_else(|| self.err("expected a number"), Ok)
    }
    fn source_name(&mut self) -> R<String> {
        let n = self.number()?;
        let end = self.i + n;
        if end > self.s.len() {
            return self.err("a source name runs past the end");
        }
        let id = String::from_utf8_lossy(&self.s[self.i..end]).into_owned();
        self.i = end;
        Ok(id)
    }

    /// `S_`, `S<seq>_` and the std abbreviations; `St` is answered by the caller (it prefixes a name).
    fn substitution(&mut self) -> R<Ty> {
        self.expect(b'S')?;
        let special = |n: &str| Ok(Ty::Named(n.to_string()));
        let c = self.peek();
        match c {
            b'a' | b'b' | b's' | b'i' | b'o' | b'd' => {
                self.i += 1;
                special(match c {
                    b'a' => "std::allocator",
                    b'b' => "std::basic_string",
                    b's' => "std::string",
                    b'i' => "std::istream",
                    b'o' => "std::ostream",
                    _ => "std::iostream",
                })
            }
            b'_' => {
                self.i += 1;
                self.sub_at(0)
            }
            _ => {
                let mut n = 0usize;
                while self.peek() != b'_' {
                    let d = self.peek();
                    let v = match d {
                        b'0'..=b'9' => d - b'0',
                        b'A'..=b'Z' => d - b'A' + 10,
                        _ => return self.err("a bad substitution"),
                    };
                    n = n * 36 + v as usize;
                    self.i += 1;
                }
                self.i += 1;
                self.sub_at(n + 1)
            }
        }
    }
    fn sub_at(&self, n: usize) -> R<Ty> {
        self.subs.get(n).cloned().map_or_else(|| self.err(&format!("substitution {n} is not defined")), Ok)
    }

    /// A template argument list `I ... E`, spelled; each argument's type in `out`.
    fn template_args(&mut self, out: &mut Vec<Ty>) -> R<String> {
        self.expect(b'I')?;
        let mut spelled = vec![];
        while !self.eat(b'E') {
            if self.i >= self.s.len() {
                return self.err("template arguments run past the end");
            }
            let (t, s) = self.template_arg()?;
            out.push(t);
            spelled.push(s);
        }
        Ok(format!("<{}>", spelled.join(",")))
    }
    fn template_arg(&mut self) -> R<(Ty, String)> {
        match self.peek() {
            b'L' => {
                self.i += 1;
                if self.eat(b'_') {
                    self.expect(b'Z')?;
                    let sig = self.encoding()?;
                    self.expect(b'E')?;
                    return Ok((Ty::Param, sig.name));
                }
                let t = self.ty()?;
                let start = self.i;
                while self.peek() != b'E' {
                    if self.i >= self.s.len() {
                        return self.err("a literal runs past the end");
                    }
                    self.i += 1;
                }
                let v = String::from_utf8_lossy(&self.s[start..self.i]).replace('n', "-");
                self.i += 1;
                Ok((t, v))
            }
            b'X' => {
                // an expression: only a template parameter (`XT_E`) occurs in the SDK's names
                self.i += 1;
                if self.peek() != b'T' {
                    return self.err("an expression template argument");
                }
                let t = self.template_param()?;
                self.expect(b'E')?;
                Ok((t, "T".into()))
            }
            b'J' => {
                self.i += 1;
                let mut v = vec![];
                while !self.eat(b'E') {
                    v.push(self.template_arg()?.1);
                }
                Ok((Ty::Param, v.join(",")))
            }
            _ => {
                let t = self.ty()?;
                let s = spell(&t);
                Ok((t, s))
            }
        }
    }
    fn template_param(&mut self) -> R<Ty> {
        self.expect(b'T')?;
        let n = if self.eat(b'_') {
            0
        } else {
            let n = self.number()? + 1;
            self.expect(b'_')?;
            n
        };
        Ok(self.targs.get(n).cloned().unwrap_or(Ty::Param))
    }

    /// An unqualified name: a source name, an operator, a constructor or destructor. Returns (spelling, is ctor/dtor
    /// or conversion).
    fn unqualified(&mut self) -> R<(String, bool)> {
        let c = self.peek();
        if c.is_ascii_digit() {
            return Ok((self.source_name()?, false));
        }
        if c == b'L' && self.peek2().is_ascii_digit() {
            self.i += 1;
            return Ok((self.source_name()?, false));
        }
        if c == b'C' || (c == b'D' && matches!(self.peek2(), b'0'..=b'5')) {
            self.i += 1;
            self.eat(b'I');
            self.i += 1;
            return Ok((if c == b'C' { "{ctor}" } else { "{dtor}" }.into(), true));
        }
        if c.is_ascii_lowercase() && self.peek2().is_ascii_alphabetic() {
            let op = [c, self.peek2()];
            self.i += 2;
            if &op == b"cv" {
                self.ty()?;
                return Ok(("operator cast".into(), true));
            }
            if &op == b"li" {
                let n = self.source_name()?;
                return Ok((format!("operator\"\"{n}"), false));
            }
            return Ok((format!("operator{}", String::from_utf8_lossy(&op)), false));
        }
        self.err("an unqualified name")
    }

    /// `N [qualifiers] prefix... E`: the qualified name, whether it ends in template arguments, and whether its last
    /// part is a constructor, destructor or conversion. Every prefix is a substitution candidate; the whole name is
    /// one only as a type (the caller adds it).
    fn nested(&mut self, targs: &mut Vec<Ty>) -> R<(String, bool, bool)> {
        self.expect(b'N')?;
        while matches!(self.peek(), b'r' | b'V' | b'K') {
            self.i += 1;
        }
        if matches!(self.peek(), b'R' | b'O') {
            self.i += 1;
        }
        let mut path = String::new();
        let (mut templ, mut special) = (false, false);
        loop {
            let c = self.peek();
            match c {
                0 => return self.err("a nested name runs past the end"),
                b'E' => {
                    self.i += 1;
                    break;
                }
                b'S' if self.peek2() == b't' => {
                    self.i += 2;
                    path = "std".into();
                    continue;
                }
                b'S' => {
                    // a substitution is a candidate already
                    let t = self.substitution()?;
                    path = spell(&t);
                    templ = false;
                    continue;
                }
                b'I' => {
                    targs.clear();
                    let args = self.template_args(targs)?;
                    path.push_str(&args);
                    templ = true;
                }
                b'T' => {
                    let t = self.template_param()?;
                    path = spell(&t);
                    templ = false;
                }
                _ => {
                    let (n, sp) = self.unqualified()?;
                    if !path.is_empty() {
                        path.push_str("::");
                    }
                    path.push_str(&n);
                    templ = false;
                    special = sp;
                }
            }
            if self.peek() != b'E' {
                self.subs.push(Ty::Named(path.clone()));
            }
        }
        Ok((path, templ, special))
    }

    fn ty(&mut self) -> R<Ty> {
        let c = self.peek();
        let builtin = |p: &mut Self, code: &str| {
            p.i += code.len();
            Ok(Ty::Builtin(code.to_string()))
        };
        match c {
            b'i' | b'l' | b'x' | b'j' | b'm' | b'y' => {
                self.ints.push(self.i);
                builtin(self, &(c as char).to_string())
            }
            b'v' | b'w' | b'b' | b'c' | b'a' | b'h' | b's' | b't' | b'n' | b'o' | b'f' | b'd' | b'e' | b'g'
            | b'z' => builtin(self, &(c as char).to_string()),
            b'D' => {
                let d = self.peek2();
                match d {
                    b'd' | b'e' | b'f' | b'h' | b'i' | b's' | b'u' | b'n' | b'a' | b'c' => {
                        let code = format!("D{}", d as char);
                        builtin(self, &code)
                    }
                    b'p' => {
                        self.i += 2;
                        let t = self.ty()?;
                        self.subs.push(t);
                        Ok(Ty::Param)
                    }
                    _ => self.err("a D-type"),
                }
            }
            b'u' => {
                self.i += 1;
                Ok(Ty::Builtin(self.source_name()?))
            }
            b'P' | b'R' | b'O' => {
                self.i += 1;
                let inner = Box::new(self.ty()?);
                let t = if c == b'P' { Ty::Ptr(inner) } else { Ty::Ref(inner) };
                self.subs.push(t.clone());
                Ok(t)
            }
            b'K' | b'V' | b'r' => {
                while matches!(self.peek(), b'K' | b'V' | b'r') {
                    self.i += 1;
                }
                let t = Ty::Const(Box::new(self.ty()?));
                self.subs.push(t.clone());
                Ok(t)
            }
            b'F' => {
                self.i += 1;
                self.eat(b'Y');
                while self.peek() != b'E' {
                    if matches!(self.peek(), b'R' | b'O') && self.s.get(self.i + 1) == Some(&b'E') {
                        self.i += 1;
                        continue;
                    }
                    if self.i >= self.s.len() {
                        return self.err("a function type runs past the end");
                    }
                    self.ty()?;
                }
                self.i += 1;
                self.subs.push(Ty::Func);
                Ok(Ty::Func)
            }
            b'A' => {
                self.i += 1;
                while self.peek() != b'_' {
                    if self.i >= self.s.len() {
                        return self.err("an array type runs past the end");
                    }
                    self.i += 1;
                }
                self.i += 1;
                let t = Ty::Array(Box::new(self.ty()?));
                self.subs.push(t.clone());
                Ok(t)
            }
            b'M' => {
                self.i += 1;
                self.ty()?;
                self.ty()?;
                self.subs.push(Ty::MemberPtr);
                Ok(Ty::MemberPtr)
            }
            b'T' => {
                let t = self.template_param()?;
                self.subs.push(t.clone());
                self.maybe_template_id(t)
            }
            b'S' if self.peek2() == b't' => {
                self.i += 2;
                let (n, _) = self.unqualified()?;
                let t = Ty::Named(format!("std::{n}"));
                self.subs.push(t.clone());
                self.maybe_template_id(t)
            }
            b'S' => {
                let t = self.substitution()?;
                self.maybe_template_id(t)
            }
            b'N' => {
                let mut targs = vec![];
                let (path, _, _) = self.nested(&mut targs)?;
                let t = Ty::Named(path);
                self.subs.push(t.clone());
                Ok(t)
            }
            b'0'..=b'9' => {
                let t = Ty::Named(self.source_name()?);
                self.subs.push(t.clone());
                self.maybe_template_id(t)
            }
            _ => self.err("a type"),
        }
    }

    /// A template name followed by its arguments: the whole is a new candidate.
    fn maybe_template_id(&mut self, t: Ty) -> R<Ty> {
        if self.peek() != b'I' {
            return Ok(t);
        }
        let mut ignored = vec![];
        let args = self.template_args(&mut ignored)?;
        let t = Ty::Named(format!("{}{args}", spell(&t)));
        self.subs.push(t.clone());
        Ok(t)
    }

    /// `<name> <bare-function-type>` (after `_Z`).
    fn encoding(&mut self) -> R<Sig> {
        let mut targs = vec![];
        let (name, templ, special) = match self.peek() {
            b'N' => self.nested(&mut targs)?,
            b'Z' => return self.err("a local name"),
            b'S' if self.peek2() == b't' => {
                self.i += 2;
                let (n, sp) = self.unqualified()?;
                let name = format!("std::{n}");
                if self.peek() == b'I' {
                    self.subs.push(Ty::Named(name.clone()));
                    let a = self.template_args(&mut targs)?;
                    (format!("{name}{a}"), true, sp)
                } else {
                    (name, false, sp)
                }
            }
            b'S' => {
                let t = self.substitution()?;
                let a = self.template_args(&mut targs)?;
                (format!("{}{a}", spell(&t)), true, false)
            }
            _ => {
                let (n, sp) = self.unqualified()?;
                if self.peek() == b'I' {
                    self.subs.push(Ty::Named(n.clone()));
                    let a = self.template_args(&mut targs)?;
                    (format!("{n}{a}"), true, sp)
                } else {
                    (n, false, sp)
                }
            }
        };
        self.targs = targs;
        if templ && !special {
            self.ty()?; // the return type
        }
        let mut params = vec![];
        while self.i < self.s.len() && !matches!(self.peek(), b'E' | b'.') {
            params.push(self.ty()?);
        }
        if params == [Ty::Builtin("v".into())] {
            params.clear();
        }
        let ints = std::mem::take(&mut self.ints);
        Ok(Sig { name, params, ints })
    }
}

/// A type's spelling, for names and the tables that key on them.
pub fn spell(t: &Ty) -> String {
    match t {
        Ty::Builtin(c) => c.clone(),
        Ty::Ptr(t) => format!("{}*", spell(t)),
        Ty::Ref(t) => format!("{}&", spell(t)),
        Ty::Const(t) => format!("const {}", spell(t)),
        Ty::Named(n) => n.clone(),
        Ty::Func => "fn".into(),
        Ty::Array(t) => format!("{}[]", spell(t)),
        Ty::MemberPtr => "memberptr".into(),
        Ty::Param => "T".into(),
    }
}

/// Reads a mangled function name (`_Z...`). C names and data are refused.
pub fn parse(name: &str) -> Result<Sig, String> {
    let s = name.as_bytes();
    if !name.starts_with("_Z") {
        return Err("not a mangled name".into());
    }
    let mut p = P { s, i: 2, subs: vec![], targs: vec![], ints: vec![] };
    let mut sig = p.encoding()?;
    // the template arguments' and parameters' integer codes, in order of position
    sig.ints.sort_unstable();
    Ok(sig)
}

/// The name with every builtin integer code folded (`i l x` → `i`, `j m y` → `j`): the 32-bit and 64-bit spellings
/// of one function agree here. None for a name `parse` refuses.
pub fn canonical(name: &str) -> Option<String> {
    let sig = parse(name).ok()?;
    let mut b = name.as_bytes().to_vec();
    for &at in &sig.ints {
        b[at] = match b[at] {
            b'i' | b'l' | b'x' => b'i',
            _ => b'j',
        };
    }
    Some(String::from_utf8_lossy(&b).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(c: &str) -> Ty {
        Ty::Builtin(c.into())
    }
    fn named(n: &str) -> Ty {
        Ty::Named(n.into())
    }
    fn ptr(t: Ty) -> Ty {
        Ty::Ptr(Box::new(t))
    }
    fn cref(t: Ty) -> Ty {
        Ty::Ref(Box::new(Ty::Const(Box::new(t))))
    }

    #[test]
    fn nested_names_and_substitutions() {
        let s = parse("_ZN2nn2fs8ReadFileEPjNS0_10FileHandleExPvj").unwrap();
        assert_eq!(s.name, "nn::fs::ReadFile");
        assert_eq!(s.params, vec![ptr(b("j")), named("nn::fs::FileHandle"), b("x"), ptr(b("v")), b("j")]);
        // S2_ is the third candidate: nn, nn::init, then PFvvE
        let s = parse("_ZN2nn4init5StartEjjPFvvES2_").unwrap();
        assert_eq!(s.params, vec![b("j"), b("j"), ptr(Ty::Func), ptr(Ty::Func)]);
        let s = parse("_ZN2nn7account9GetUserIdEPNS0_3UidERKNS0_10UserHandleE").unwrap();
        assert_eq!(s.params, vec![ptr(named("nn::account::Uid")), cref(named("nn::account::UserHandle"))]);
        assert!(parse("_ZN2nn2oe10InitializeEv").unwrap().params.is_empty());
        let s = parse("_ZN2nn3hid23MergeSingleJoyAsDualJoyERKjS2_").unwrap();
        assert_eq!(s.params, vec![cref(b("j")), cref(b("j"))]);
    }

    #[test]
    fn templates_literals_and_return_types() {
        let s = parse("_ZN2nn3hid24SetSupportedNpadStyleSetENS_4util10BitFlagSetILi32ENS0_12NpadStyleTagEEE").unwrap();
        assert_eq!(s.params, vec![named("nn::util::BitFlagSet<32,nn::hid::NpadStyleTag>")]);
        // a template function: its return type (v) comes first and is not a parameter
        let s = parse("_ZN2nn3hid19GetTouchScreenStateILj1EEEvPNS0_16TouchScreenStateIXT_EEE").unwrap();
        assert_eq!(s.params, vec![ptr(named("nn::hid::TouchScreenState<T>"))]);
        assert_eq!(s.ints.len(), 1, "the literal's type code");
        let s = parse("_ZNK2nn3mii8Database8GetCountEi").unwrap();
        assert_eq!((s.name.as_str(), s.params.clone()), ("nn::mii::Database::GetCount", vec![b("i")]));
    }

    #[test]
    fn canonical_forms_meet_across_widths() {
        let pairs = [
            ("_ZN2nn2fs8MountRomEPKcPvj", "_ZN2nn2fs8MountRomEPKcPvm"),
            ("_ZN2nn2fs8ReadFileEPjNS0_10FileHandleExPvj", "_ZN2nn2fs8ReadFileEPmNS0_10FileHandleElPvm"),
            ("_ZN2nn3hid22SetSupportedNpadIdTypeEPKjj", "_ZN2nn3hid22SetSupportedNpadIdTypeEPKjm"),
            (
                "_ZN2nn3hid19GetTouchScreenStateILj1EEEvPNS0_16TouchScreenStateIXT_EEE",
                "_ZN2nn3hid19GetTouchScreenStateILm1EEEvPNS0_16TouchScreenStateIXT_EEE",
            ),
        ];
        for (a, b) in pairs {
            assert_eq!(canonical(a), canonical(b), "{a} / {b}");
        }
        // identifiers holding the letters are not touched
        assert_ne!(canonical("_ZN2nn2fs8MountRomEPKcPvj"), canonical("_ZN2nn2fs8MountRimEPKcPvj"));
        assert_eq!(canonical("memcpy"), None);
    }
}
