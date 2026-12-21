//! The theme expression language (docs/THEMING-DESIGN.md § 4): small, total,
//! pure. `expr := number | #hex | $name | fn(expr,…) | expr (+|-|*|/) expr |
//! (expr)`. No strings ops, loops, recursion, I/O, randomness or time; the
//! only state is the variable DAG the caller resolves through a callback.
//!
//! Every function is total (bad input is an `Err(String)`, never a panic);
//! work is bounded by a node budget the caller threads through
//! [`parse`] and by [`max_depth`] (nesting <= 16).

use crate::kit::{composited_contrast_ratio, contrast_ratio};
use egui::Color32;

/// A resolved value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num(f64),
    Bool(bool),
    /// Unmultiplied RGBA bytes.
    Color([u8; 4]),
    Str(String),
    Vec2(f64, f64),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Num(_) => "a number",
            Value::Bool(_) => "a boolean",
            Value::Color(_) => "a color",
            Value::Str(_) => "a string",
            Value::Vec2(..) => "a [x, y] pair",
        }
    }
}

/// Parse failure: either a plain message or the (fatal) work budget.
#[derive(Debug)]
pub enum ExprErr {
    Msg(String),
    Budget,
}

impl From<String> for ExprErr {
    fn from(s: String) -> Self {
        ExprErr::Msg(s)
    }
}

#[derive(Clone, Debug)]
pub enum Ex {
    Num(f64),
    Color([u8; 4]),
    Var(String),
    Call(String, Vec<Ex>),
    Bin(char, Box<Ex>, Box<Ex>),
    Neg(Box<Ex>),
}

/// Maximum expression nesting depth (design D5: depth ≤ 16).
pub fn max_depth() -> usize {
    16
}

/// `#rgb` / `#rrggbb` / `#rrggbbaa` → unmultiplied RGBA.
pub fn parse_hex(s: &str) -> Option<[u8; 4]> {
    let h = s.strip_prefix('#')?;
    if !h.is_ascii() || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let d = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).ok().map(|v| v * 17);
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    match h.len() {
        3 => Some([d(0)?, d(1)?, d(2)?, 255]),
        6 => Some([b(0)?, b(2)?, b(4)?, 255]),
        8 => Some([b(0)?, b(2)?, b(4)?, b(6)?]),
        _ => None,
    }
}

pub fn to_color32(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    budget: &'a mut usize,
}

/// Parse `src`, charging every node against `budget` (remaining nodes).
pub fn parse(src: &str, budget: &mut usize) -> Result<Ex, ExprErr> {
    let mut p = Parser { s: src.as_bytes(), i: 0, budget };
    let e = p.expr(0)?;
    p.skip();
    if p.i < p.s.len() {
        return Err(format!("unexpected `{}` in expression", src[p.i..].chars().next().unwrap_or('?')).into());
    }
    Ok(e)
}

impl Parser<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn spend(&mut self) -> Result<(), ExprErr> {
        if *self.budget == 0 {
            return Err(ExprErr::Budget);
        }
        *self.budget -= 1;
        Ok(())
    }
    fn expr(&mut self, depth: usize) -> Result<Ex, ExprErr> {
        if depth > max_depth() {
            return Err("expression budget exceeded: nested deeper than 16".to_string().into());
        }
        let mut l = self.term(depth)?;
        loop {
            self.skip();
            match self.s.get(self.i) {
                Some(&c) if c == b'+' || c == b'-' => {
                    self.i += 1;
                    self.spend()?;
                    let r = self.term(depth)?;
                    l = Ex::Bin(c as char, Box::new(l), Box::new(r));
                }
                _ => return Ok(l),
            }
        }
    }
    fn term(&mut self, depth: usize) -> Result<Ex, ExprErr> {
        let mut l = self.unary(depth)?;
        loop {
            self.skip();
            match self.s.get(self.i) {
                Some(&c) if c == b'*' || c == b'/' => {
                    self.i += 1;
                    self.spend()?;
                    let r = self.unary(depth)?;
                    l = Ex::Bin(c as char, Box::new(l), Box::new(r));
                }
                _ => return Ok(l),
            }
        }
    }
    fn unary(&mut self, depth: usize) -> Result<Ex, ExprErr> {
        if depth > max_depth() {
            return Err("expression budget exceeded: nested deeper than 16".to_string().into());
        }
        self.skip();
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
            self.spend()?;
            let e = self.unary(depth + 1)?;
            return Ok(Ex::Neg(Box::new(e)));
        }
        self.atom(depth)
    }
    fn ident(&mut self) -> String {
        let st = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[st..self.i]).into_owned()
    }
    fn atom(&mut self, depth: usize) -> Result<Ex, ExprErr> {
        self.skip();
        self.spend()?;
        let Some(&c) = self.s.get(self.i) else {
            return Err("expression ends early".to_string().into());
        };
        if c == b'(' {
            self.i += 1;
            let e = self.expr(depth + 1)?;
            self.skip();
            if self.s.get(self.i) != Some(&b')') {
                return Err("missing `)`".to_string().into());
            }
            self.i += 1;
            return Ok(e);
        }
        if c == b'#' {
            let st = self.i;
            self.i += 1;
            while self.i < self.s.len() && self.s[self.i].is_ascii_hexdigit() {
                self.i += 1;
            }
            let t = String::from_utf8_lossy(&self.s[st..self.i]).into_owned();
            return parse_hex(&t).map(Ex::Color).ok_or_else(|| format!("bad color `{t}`").into());
        }
        if c == b'$' {
            self.i += 1;
            let mut n = self.ident();
            if n.is_empty() {
                return Err("`$` needs a variable name".to_string().into());
            }
            // v331 (T4, additive): a variable REFERENCE may carry dotted /
            // bracketed path segments — `$vm.track[3].fader`, `$vm.edges[k]`
            // view-model bindings (design § 11.10 item 3). A plain `$name`
            // (no dot/bracket) parses EXACTLY as before, so every theme file
            // that resolved pre-T4 resolves identically; the segments are
            // resolved by the caller's variable callback at eval time (the
            // theme module answers `$vm.*` paths, vars keep plain names).
            loop {
                match self.s.get(self.i) {
                    Some(&b'.') => {
                        self.i += 1;
                        let seg = self.ident();
                        if seg.is_empty() {
                            return Err(format!("bad variable path `${n}` — expected a name after `.`").into());
                        }
                        n.push('.');
                        n.push_str(&seg);
                    }
                    Some(&b'[') => {
                        self.i += 1;
                        let st = self.i;
                        while self.s.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                            self.i += 1;
                        }
                        let digits = &self.s[st..self.i];
                        if digits.is_empty() {
                            return Err(format!("bad variable path `${n}` — `[` needs an index").into());
                        }
                        if digits.len() > 5 {
                            return Err(format!("bad variable path `${n}` — index over 5 digits").into());
                        }
                        if self.s.get(self.i) != Some(&b']') {
                            return Err(format!("bad variable path `${n}` — missing `]`").into());
                        }
                        self.i += 1;
                        n.push('[');
                        n.push_str(std::str::from_utf8(digits).unwrap_or("0"));
                        n.push(']');
                    }
                    _ => break,
                }
            }
            return Ok(Ex::Var(n));
        }
        if c.is_ascii_digit() || c == b'.' {
            let st = self.i;
            while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.') {
                self.i += 1;
            }
            let t = String::from_utf8_lossy(&self.s[st..self.i]).into_owned();
            return t.parse::<f64>().map(Ex::Num).map_err(|_| format!("bad number `{t}`").into());
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let name = self.ident();
            self.skip();
            if self.s.get(self.i) != Some(&b'(') {
                return Err(format!("`{name}` is not a function call — variables are written `${name}`").into());
            }
            self.i += 1;
            let mut args = Vec::new();
            loop {
                self.skip();
                if self.s.get(self.i) == Some(&b')') {
                    self.i += 1;
                    break;
                }
                if !args.is_empty() {
                    if self.s.get(self.i) != Some(&b',') {
                        return Err(format!("expected `,` or `)` in {name}(…)").into());
                    }
                    self.i += 1;
                }
                args.push(self.expr(depth + 1)?);
            }
            return Ok(Ex::Call(name, args));
        }
        Err(format!("unexpected `{}` in expression", c as char).into())
    }
}

fn num(v: &Value, what: &str) -> Result<f64, String> {
    match v {
        Value::Num(n) => Ok(*n),
        o => Err(format!("{what} needs a number, got {}", o.type_name())),
    }
}

fn col(v: &Value, what: &str) -> Result<[u8; 4], String> {
    match v {
        Value::Color(c) => Ok(*c),
        o => Err(format!("{what} needs a color, got {}", o.type_name())),
    }
}

fn byte(x: f64) -> u8 {
    x.round().clamp(0.0, 255.0) as u8
}

fn mix_rgb(a: [u8; 4], to: [f64; 3], t: f64) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let ch = |i: usize| byte(a[i] as f64 + (to[i] - a[i] as f64) * t);
    [ch(0), ch(1), ch(2), a[3]]
}

fn finite(x: f64, what: &str) -> Result<Value, String> {
    if x.is_finite() {
        Ok(Value::Num(x))
    } else {
        Err(format!("{what} is not a finite number"))
    }
}

/// Evaluate with a variable resolver (`$name` → value).
pub fn eval(e: &Ex, vars: &mut dyn FnMut(&str) -> Result<Value, String>) -> Result<Value, String> {
    match e {
        Ex::Num(n) => Ok(Value::Num(*n)),
        Ex::Color(c) => Ok(Value::Color(*c)),
        Ex::Var(n) => vars(n),
        Ex::Neg(x) => finite(-num(&eval(x, vars)?, "unary `-`")?, "result"),
        Ex::Bin(op, a, b) => {
            let (x, y) = (num(&eval(a, vars)?, "arithmetic")?, num(&eval(b, vars)?, "arithmetic")?);
            match op {
                '+' => finite(x + y, "sum"),
                '-' => finite(x - y, "difference"),
                '*' => finite(x * y, "product"),
                _ if y == 0.0 => Err("division by zero".into()),
                _ => finite(x / y, "quotient"),
            }
        }
        Ex::Call(name, args) => {
            // v451: eval runs per control per frame under the analog skins
            // (the fader paint[] is ~136 call nodes) and nearly every
            // function takes <= 3 args, so those evaluate into a stack
            // buffer — no heap Vec per call node. Only the 4-arg `rgba`
            // and the arity-error shapes (> 3 args) take the heap path.
            // Evaluation order and error short-circuiting are unchanged.
            if args.len() <= 3 {
                let mut buf = [Value::Num(0.0), Value::Num(0.0), Value::Num(0.0)];
                for (slot, a) in buf.iter_mut().zip(args) {
                    *slot = eval(a, vars)?;
                }
                return call(name, &buf[..args.len()]);
            }
            let mut v = Vec::with_capacity(args.len());
            for a in args {
                v.push(eval(a, vars)?);
            }
            call(name, &v)
        }
    }
}

fn arity(name: &str, v: &[Value], n: usize) -> Result<(), String> {
    if v.len() == n {
        Ok(())
    } else {
        Err(format!("{name}() takes {n} argument{}, got {}", if n == 1 { "" } else { "s" }, v.len()))
    }
}

fn call(name: &str, v: &[Value]) -> Result<Value, String> {
    match name {
        "mix" => {
            arity(name, v, 3)?;
            let t = num(&v[2], "mix() weight")?;
            match (&v[0], &v[1]) {
                (Value::Num(a), Value::Num(b)) => finite(a + (b - a) * t.clamp(0.0, 1.0), "mix()"),
                (Value::Color(a), Value::Color(b)) => {
                    let mut c = mix_rgb(*a, [b[0] as f64, b[1] as f64, b[2] as f64], t);
                    c[3] = byte(a[3] as f64 + (b[3] as f64 - a[3] as f64) * t.clamp(0.0, 1.0));
                    Ok(Value::Color(c))
                }
                _ => Err("mix() needs two colors or two numbers".into()),
            }
        }
        "lighten" | "darken" => {
            arity(name, v, 2)?;
            let c = col(&v[0], name)?;
            let k = num(&v[1], name)?;
            let to = if name == "lighten" { [255.0; 3] } else { [0.0; 3] };
            Ok(Value::Color(mix_rgb(c, to, k)))
        }
        "alpha" => {
            arity(name, v, 2)?;
            let c = col(&v[0], name)?;
            let a = num(&v[1], "alpha()")?;
            Ok(Value::Color([c[0], c[1], c[2], byte(a * 255.0)]))
        }
        "rgb" => {
            arity(name, v, 3)?;
            let (r, g, b) = (num(&v[0], "rgb()")?, num(&v[1], "rgb()")?, num(&v[2], "rgb()")?);
            Ok(Value::Color([byte(r), byte(g), byte(b), 255]))
        }
        "rgba" => {
            arity(name, v, 4)?;
            let (r, g, b, a) =
                (num(&v[0], "rgba()")?, num(&v[1], "rgba()")?, num(&v[2], "rgba()")?, num(&v[3], "rgba()")?);
            Ok(Value::Color([byte(r), byte(g), byte(b), byte(a * 255.0)]))
        }
        "min" | "max" => {
            arity(name, v, 2)?;
            let (a, b) = (num(&v[0], name)?, num(&v[1], name)?);
            Ok(Value::Num(if name == "min" { a.min(b) } else { a.max(b) }))
        }
        "clamp" => {
            arity(name, v, 3)?;
            let (x, lo, hi) = (num(&v[0], name)?, num(&v[1], name)?, num(&v[2], name)?);
            if lo > hi {
                return Err("clamp(): min is above max".into());
            }
            Ok(Value::Num(x.clamp(lo, hi)))
        }
        "contrast" => {
            arity(name, v, 2)?;
            let (a, b) = (col(&v[0], name)?, col(&v[1], name)?);
            Ok(Value::Num(contrast_ratio(to_color32(a), to_color32(b)) as f64))
        }
        "ensure_contrast" => {
            arity(name, v, 3)?;
            let (fg, bg) = (col(&v[0], name)?, col(&v[1], name)?);
            let want = num(&v[2], name)?.clamp(1.0, 21.0) as f32;
            let bgc = to_color32(bg);
            // Nudge toward whichever pole reads best on this background.
            let toward_white = contrast_ratio(Color32::WHITE, bgc) >= contrast_ratio(Color32::BLACK, bgc);
            let pole = if toward_white { [255.0; 3] } else { [0.0; 3] };
            let mut best = fg;
            for step in 0..=64u32 {
                best = mix_rgb(fg, pole, step as f64 / 64.0);
                // v1018 (card t_4c2d282a): judge the COMPOSITED pixel — when
                // `fg` carries alpha the nudge must reach the floor on what
                // actually paints (source-over blend), not on raw RGB.
                if composited_contrast_ratio(to_color32(best), bgc) >= want {
                    break;
                }
            }
            Ok(Value::Color(best))
        }
        "sel" => {
            // v338 (ANALOG-1, card t_1403f4be): conditional selection —
            // `sel(cond, a, b)` picks `a` when `cond` is true, else `b`
            // (the branches share their type at the USE site). Additive:
            // the language had no bool-consuming function; the analog
            // theme's state-driven lamp plates need one — the minimal
            // form of § 11.11.4's "comparison functions are a follow-up".
            // Existing inputs are unaffected (the name was unknown before).
            arity(name, v, 3)?;
            match &v[0] {
                Value::Bool(c) => Ok(if *c { v[1].clone() } else { v[2].clone() }),
                o => Err(format!("sel() needs a boolean condition, got {}", o.type_name())),
            }
        }
        // v358 (ANALOG-2): the boolean combinators the cable gates need
        // (`when: =and($show, $is_sc)`). The language has no bool
        // literals and no comparison operators; these are the minimal
        // additive set — `sel` consumes the result.
        "and" | "or" => {
            arity(name, v, 2)?;
            match (&v[0], &v[1]) {
                (Value::Bool(a), Value::Bool(b)) => {
                    Ok(Value::Bool(if name == "and" { *a && *b } else { *a || *b }))
                }
                _ => Err(format!("{name}() needs two booleans")),
            }
        }
        "not" => {
            arity(name, v, 1)?;
            match &v[0] {
                Value::Bool(a) => Ok(Value::Bool(!*a)),
                o => Err(format!("not() needs a boolean, got {}", o.type_name())),
            }
        }
        _ => Err(format!("unknown function `{name}()`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Result<Value, String> {
        let mut budget = 4096usize;
        let ex = parse(src, &mut budget).map_err(|e| format!("{e:?}"))?;
        eval(&ex, &mut |n| Err(format!("unknown variable ${n}")))
    }

    #[test]
    fn v302_theme_expr_functions_and_precedence() {
        assert_eq!(run("1 + 2 * 3").unwrap(), Value::Num(7.0));
        assert_eq!(run("(1 + 2) * 3").unwrap(), Value::Num(9.0));
        assert_eq!(run("-2 * -3").unwrap(), Value::Num(6.0));
        assert_eq!(run("clamp(9, 0, 4)").unwrap(), Value::Num(4.0));
        assert_eq!(run("mix(#000000, #ffffff, 0.5)").unwrap(), Value::Color([128, 128, 128, 255]));
        assert_eq!(run("lighten(#000, 1)").unwrap(), Value::Color([255, 255, 255, 255]));
        assert_eq!(run("alpha(#ff0000, 0.5)").unwrap(), Value::Color([255, 0, 0, 128]));
        assert_eq!(run("rgb(300, -4, 1.4)").unwrap(), Value::Color([255, 0, 1, 255]));
        let Value::Num(c) = run("contrast(#000000, #ffffff)").unwrap() else { panic!() };
        assert!((c - 21.0).abs() < 0.01, "{c}");
    }

    #[test]
    fn v302_theme_expr_ensure_contrast_reaches_the_floor() {
        // A mid-gray on a mid-gray panel cannot read; ensure_contrast fixes it.
        let Value::Color(c) = run("ensure_contrast(#777777, #808080, 3.0)").unwrap() else { panic!() };
        let r = contrast_ratio(to_color32(c), to_color32([128, 128, 128, 255]));
        assert!(r >= 3.0, "ratio {r}");
        // Already-readable input is returned unchanged.
        assert_eq!(run("ensure_contrast(#ffffff, #000000, 3.0)").unwrap(), Value::Color([255, 255, 255, 255]));
    }

    /// v338 (ANALOG-1): `sel(cond, a, b)` — the bool-consuming selector
    /// the analog lamp plates bind their state colors with. Additive:
    /// every pre-v338 input resolves identically (the name was unknown).
    /// NOTE: the language has NO bool literals — conditions arrive as
    /// BINDINGS (the seam's $mute/$solo/$rec, the VM's flags), exactly
    /// how the theme files use it; the vars callback plays that role.
    #[test]
    fn v338_sel_picks_by_boolean() {
        let run_vars = |src: &str, vars: &[(&str, Value)]| -> Result<Value, String> {
            let mut budget = 4096usize;
            let ex = parse(src, &mut budget).map_err(|e| format!("{e:?}"))?;
            eval(&ex, &mut |n| {
                vars.iter()
                    .find(|(k, _)| *k == n)
                    .map(|(_, v)| v.clone())
                    .ok_or_else(|| format!("unknown variable ${n}"))
            })
        };
        // Colors — the lamp-plate path.
        assert_eq!(
            run_vars("sel($m, #ff0000, #00ff00)", &[("m", Value::Bool(true))]).unwrap(),
            Value::Color([255, 0, 0, 255])
        );
        assert_eq!(
            run_vars("sel($m, #ff0000, #00ff00)", &[("m", Value::Bool(false))]).unwrap(),
            Value::Color([0, 255, 0, 255])
        );
        // Numbers.
        assert_eq!(run_vars("sel($m, 5, 9)", &[("m", Value::Bool(true))]).unwrap(), Value::Num(5.0));
        assert_eq!(run_vars("sel($m, 5, 9)", &[("m", Value::Bool(false))]).unwrap(), Value::Num(9.0));
        // Nesting = the priority chain (the toggle-plate idiom).
        assert_eq!(
            run_vars("sel($m, 1, sel($s, 2, 3))", &[("m", Value::Bool(false)), ("s", Value::Bool(true))]).unwrap(),
            Value::Num(2.0)
        );
        // A non-bool condition is a rejection, never a silent pick.
        assert!(run_vars("sel($m, 2, 3)", &[("m", Value::Num(1.0))]).is_err());
        assert!(run_vars("sel($m, 1, 2)", &[("m", Value::Color([0, 0, 0, 255]))]).is_err());
        // Arity is enforced like every other function.
        assert!(run_vars("sel($m, 1)", &[("m", Value::Bool(true))]).is_err());
        // Additive: the pre-v338 language never knew the name — a bare
        // `sel(...)` with no bool in reach still errors, and every other
        // function is untouched (the v302 suite owns those).
        assert!(run_vars("sel(1, 2, 3)", &[]).is_err());
    }

    // v451: a per-THREAD counting allocator (lib-test binary only) so the
    // no-alloc pin measures just its own thread — backend threads other
    // tests spawned cannot perturb the count. v560: the allocator itself
    // moved to `crate::testing_alloc` (one `#[global_allocator]` per
    // binary — the audio v560 pin shares it); `allocs_during` semantics
    // are unchanged.
    use crate::testing_alloc::allocs_during;

    /// v451: the call arms (<= 3 args — every function but `rgba`) evaluate
    /// into a stack buffer, so a call node costs ZERO heap allocations. The
    /// shapes are the analog fader skin's own idioms (136 call nodes per
    /// `skin_paint`; before v451 each one paid a `Vec`). The 4-arg `rgba`
    /// keeps the heap path and doubles as the negative control proving the
    /// counter actually counts.
    #[test]
    fn v451_expr_call_nodes_do_not_heap_allocate() {
        let vars = |n: &str| -> Result<Value, String> {
            Ok(match n {
                "w" => Value::Num(18.0),
                "h" => Value::Num(120.0),
                "norm" => Value::Num(0.4),
                "active" | "hover" => Value::Bool(n == "hover"),
                _ => return Err("unknown".into()),
            })
        };
        let parse_ok = |src: &str| {
            let mut budget = 4096usize;
            parse(src, &mut budget).map_err(|e| format!("{e:?}")).expect("parses")
        };
        // Parsed OUTSIDE the counted window (parsing allocates by design).
        let zero_alloc = [
            "clamp($h - $w, 0.0, 1.0) * 0.5 * ($w - (min($w, $h) - 2.0))",
            "($norm * max($w, $h) + (0.3 - 0.6 * $norm) * min($w, $h)) - 0.5 * 1.5",
            "sel($active, #d9a45f, sel($hover, #8a7d68, #4c4133))",
            "mix(#000000, #ffffff, 0.5)",
            "alpha(#ff0000, 0.5)",
            "lighten(#102030, 0.2)",
            "rgb(1, 2, 3)",
            "and($active, not($hover))",
        ]
        .map(|s| (s, parse_ok(s)));
        for (src, ex) in &zero_alloc {
            let mut resolve = vars;
            let n = allocs_during(|| {
                for _ in 0..100 {
                    let _ = eval(ex, &mut resolve).expect("evaluates");
                }
            });
            assert_eq!(n, 0, "`{src}` heap-allocated {n} time(s) over 100 evals");
        }
        // Negative control: 4 args take the heap path (and prove the counter).
        let rgba = parse_ok("rgba(1, 2, 3, 0.5)");
        let mut resolve = vars;
        let n = allocs_during(|| {
            let _ = eval(&rgba, &mut resolve).unwrap();
        });
        assert!(n >= 1, "the 4-arg heap path must register on the counter (got {n})");
    }

    /// v451: the stack-buffer path is behavior-identical — argument order,
    /// first-error short-circuit, and every arity shape (0..=4+ args).
    #[test]
    fn v451_expr_stack_args_keep_order_errors_and_arity() {
        // Left-to-right evaluation, and the first resolver error stops it.
        let seen = std::cell::RefCell::new(Vec::<String>::new());
        let mut budget = 4096usize;
        let ex = parse("clamp($a, $b, $c)", &mut budget).expect("parses");
        let r = eval(&ex, &mut |n| {
            seen.borrow_mut().push(n.to_string());
            if n == "b" { Err("boom".into()) } else { Ok(Value::Num(1.0)) }
        });
        assert_eq!(r, Err("boom".to_string()));
        assert_eq!(*seen.borrow(), ["a", "b"], "args evaluate in order and stop at the first error");
        // Values flow to the right slots (non-commutative: clamp(x, lo, hi)).
        assert_eq!(run("clamp(9, 0, 4)").unwrap(), Value::Num(4.0));
        assert_eq!(run("clamp(-9, 0, 4)").unwrap(), Value::Num(0.0));
        assert!(run("clamp(1, 5, 2)").unwrap_err().contains("min is above max"));
        assert_eq!(run("rgba(300, -4, 1.4, 0.5)").unwrap(), Value::Color([255, 0, 1, 128]));
        // Arity errors report the true supplied count at every size.
        for (src, needle) in [
            ("not()", "takes 1 argument, got 0"),
            ("min(1)", "takes 2 arguments, got 1"),
            ("clamp(1, 2)", "takes 3 arguments, got 2"),
            ("sel(1, 2, 3, 4)", "takes 3 arguments, got 4"),
            ("rgba(1, 2, 3)", "takes 4 arguments, got 3"),
            ("rgb(1, 2, 3, 4)", "takes 3 arguments, got 4"),
        ] {
            let e = run(src).unwrap_err();
            assert!(e.contains(needle), "{src}: {e}");
        }
    }

    #[test]
    fn v302_theme_expr_errors_are_messages_not_panics() {
        for (src, needle) in [
            ("1 / 0", "division by zero"),
            ("nope(1)", "unknown function"),
            ("mix(1)", "takes 3"),
            ("$x", "unknown variable $x"),
            ("1 +", "ends early"),
            ("(1", "missing `)`"),
            ("#12", "bad color"),
            ("fg", "not a function call"),
            ("#fff + 1", "needs a number"),
        ] {
            let e = run(src).unwrap_err();
            assert!(e.contains(needle), "{src}: {e}");
        }
    }

    #[test]
    fn v960_unary_minus_run_is_depth_bounded_on_a_small_stack() {
        // 5000 `-` is inside MAX_NODES; must Err, not overflow the stack.
        let src = format!("{}1", "-".repeat(5000));
        let h = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut b = 100_000usize;
                parse(&src, &mut b).is_err()
            })
            .expect("spawn");
        assert!(h.join().expect("no stack overflow"), "5000 minuses must be an Err");
        assert_eq!(run("--3"), Ok(Value::Num(3.0)));
        assert!(run(&format!("{}1", "-".repeat(16))).is_ok(), "16 minuses stay legal");
    }

    #[test]
    fn v302_theme_expr_budget_and_depth_are_enforced() {
        let mut b = 4usize;
        assert!(matches!(parse("1+2+3+4+5+6", &mut b), Err(ExprErr::Budget)));
        let deep = format!("{}1{}", "(".repeat(40), ")".repeat(40));
        let mut b = 4096usize;
        match parse(&deep, &mut b) {
            Err(ExprErr::Msg(m)) => assert!(m.contains("deeper"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    /// v331 (T4, additive): dotted/bracketed variable paths parse into ONE
    /// Var carrying the full path (the caller's resolver answers them); a
    /// plain `$name` is unchanged, and malformed paths are messages.
    #[test]
    fn v331_expr_var_paths_parse() {
        fn paths_of(src: &str) -> Vec<String> {
            let mut seen: Vec<String> = Vec::new();
            let mut budget = 4096usize;
            if let Ok(ex) = parse(src, &mut budget) {
                let _ = eval(&ex, &mut |n| {
                    seen.push(n.to_string());
                    Err(format!("unknown variable ${n}"))
                });
            }
            seen
        }
        assert_eq!(paths_of("$vm.track[3].fader"), vec!["vm.track[3].fader".to_string()]);
        assert_eq!(paths_of("$vm.edges[0].src"), vec!["vm.edges[0].src".to_string()]);
        // Plain names keep the exact old behavior.
        assert_eq!(paths_of("$x"), vec!["x".to_string()]);
        // Two vars in one expression: eval short-circuits on the first
        // unknown, so collect them STRUCTURALLY from the parsed tree.
        fn vars_of(src: &str) -> Vec<String> {
            fn walk(ex: &Ex, out: &mut Vec<String>) {
                match ex {
                    Ex::Var(n) => out.push(n.clone()),
                    Ex::Call(_, args) => args.iter().for_each(|a| walk(a, out)),
                    Ex::Bin(_, a, b) => {
                        walk(a, out);
                        walk(b, out);
                    }
                    Ex::Neg(a) => walk(a, out),
                    _ => {}
                }
            }
            let mut budget = 4096usize;
            let ex = parse(src, &mut budget).expect("parses");
            let mut out = Vec::new();
            walk(&ex, &mut out);
            out
        }
        assert_eq!(
            vars_of("$a + $b[2]"),
            vec!["a".to_string(), "b[2]".to_string()]
        );
        // Malformed paths are error messages, never panics.
        for (src, needle) in [
            ("$a.", "after `.`"),
            ("$a[", "needs an index"),
            ("$a[1", "missing `]`"),
            ("$a[123456]", "over 5 digits"),
            ("$a..b", "after `.`"),
        ] {
            let mut budget = 4096usize;
            match parse(src, &mut budget) {
                Err(ExprErr::Msg(m)) => assert!(m.contains(needle), "{src}: {m}"),
                other => panic!("{src} should not parse: {other:?}"),
            }
        }
    }
}
