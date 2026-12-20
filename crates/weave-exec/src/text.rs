//! Text helpers for `data.text`, `data.fake` and `data.parse`: spintax,
//! random strings, transliteration, arithmetic, made-up people and a small
//! JSONPath.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

/// A small fast random generator (SplitMix64). Not for secrets.
pub struct Rng(u64);

impl Rng {
    /// Seeded from the clock and a process counter, so jobs started in the
    /// same instant still differ.
    pub fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let c = COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
        Self(t ^ c ^ (std::process::id() as u64).rotate_left(32))
    }

    #[cfg(test)]
    pub fn seeded(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n` (`n` > 0).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }

    /// A number in `min..=max`.
    pub fn range(&mut self, min: i64, max: i64) -> i64 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        let span = (hi - lo) as u64 + 1;
        lo + self.below(span) as i64
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// Expand spintax: `{Hi|Hello} {there|friend}`, nested groups allowed.
/// `\{`, `\|` and `\}` are literal.
pub fn spin(src: &str, rng: &mut Rng) -> String {
    fn group(chars: &[char], i: &mut usize, rng: &mut Rng, top: bool) -> String {
        // Collect the alternatives of one group, choosing as we go.
        let mut options: Vec<String> = vec![String::new()];
        while *i < chars.len() {
            let c = chars[*i];
            *i += 1;
            match c {
                '\\' if *i < chars.len() => {
                    options.last_mut().unwrap().push(chars[*i]);
                    *i += 1;
                }
                '{' => {
                    let inner = group(chars, i, rng, false);
                    options.last_mut().unwrap().push_str(&inner);
                }
                '}' if !top => {
                    return rng.pick(&options).clone();
                }
                '|' if !top => options.push(String::new()),
                c => options.last_mut().unwrap().push(c),
            }
        }
        if top {
            options.concat()
        } else {
            // Unclosed group: keep it as written.
            format!("{{{}", options.join("|"))
        }
    }
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    group(&chars, &mut i, rng, true)
}

/// A random string of `len` characters from a named set or the given ones.
pub fn random_string(len: usize, charset: &str, rng: &mut Rng) -> String {
    let set: Vec<char> = match charset {
        "letters" => ('a'..='z').chain('A'..='Z').collect(),
        "lower" => ('a'..='z').collect(),
        "upper" => ('A'..='Z').collect(),
        "digits" => ('0'..='9').collect(),
        "hex" => "0123456789abcdef".chars().collect(),
        "" | "alnum" => ('a'..='z').chain('A'..='Z').chain('0'..='9').collect(),
        custom => custom.chars().collect(),
    };
    (0..len).map(|_| *rng.pick(&set)).collect()
}

/// A random version 4 UUID.
pub fn uuid(rng: &mut Rng) -> String {
    let a = rng.next_u64();
    let b = rng.next_u64();
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.to_le_bytes());
    bytes[8..].copy_from_slice(&b.to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

/// Cyrillic (Ukrainian and Russian) to Latin letters, other text unchanged.
/// Ukrainian follows the 2010 national system.
pub fn translit(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let chars: Vec<char> = src.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let word_start = i == 0 || !chars[i - 1].is_alphabetic();
        let latin = match lower {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "h",
            'ґ' => "g",
            'д' => "d",
            'е' => "e",
            'є' => {
                if word_start {
                    "ye"
                } else {
                    "ie"
                }
            }
            'ё' => "yo",
            'ж' => "zh",
            'з' => "z",
            'и' => "y",
            'і' => "i",
            'ї' => {
                if word_start {
                    "yi"
                } else {
                    "i"
                }
            }
            'й' => {
                if word_start {
                    "y"
                } else {
                    "i"
                }
            }
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "kh",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "shch",
            'ъ' | 'ь' | '\'' | '’' => "",
            'ы' => "y",
            'э' => "e",
            'ю' => {
                if word_start {
                    "yu"
                } else {
                    "iu"
                }
            }
            'я' => {
                if word_start {
                    "ya"
                } else {
                    "ia"
                }
            }
            _ => {
                out.push(c);
                continue;
            }
        };
        if c.is_uppercase() {
            let next_upper = chars.get(i + 1).is_some_and(|n| n.is_uppercase());
            let mut it = latin.chars();
            if let Some(first) = it.next() {
                out.extend(first.to_uppercase());
                let rest: String = it.collect();
                if next_upper {
                    out.push_str(&rest.to_uppercase());
                } else {
                    out.push_str(&rest);
                }
            }
        } else {
            out.push_str(latin);
        }
    }
    out
}

/// Every word with a capital first letter.
pub fn title_case(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut start = true;
    for c in src.chars() {
        if start && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            start = false;
        } else {
            out.extend(c.to_lowercase());
            if !c.is_alphanumeric() {
                start = true;
            }
        }
    }
    out
}

/// Percent-encode everything but unreserved characters.
pub fn url_encode(src: &str) -> String {
    let mut out = String::new();
    for b in src.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn url_decode(src: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push(h * 16 + l);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Evaluate arithmetic: `+ - * / %`, `^` (power), parentheses, unary minus,
/// and the functions `round`, `floor`, `ceil`, `abs`, `min`, `max`.
pub fn math(src: &str) -> Result<f64, String> {
    struct P<'a> {
        s: &'a [u8],
        i: usize,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn eat(&mut self, c: u8) -> bool {
            self.ws();
            if self.s.get(self.i) == Some(&c) {
                self.i += 1;
                true
            } else {
                false
            }
        }
        fn expr(&mut self) -> Result<f64, String> {
            let mut v = self.term()?;
            loop {
                if self.eat(b'+') {
                    v += self.term()?;
                } else if self.eat(b'-') {
                    v -= self.term()?;
                } else {
                    return Ok(v);
                }
            }
        }
        fn term(&mut self) -> Result<f64, String> {
            let mut v = self.power()?;
            loop {
                if self.eat(b'*') {
                    v *= self.power()?;
                } else if self.eat(b'/') {
                    let d = self.power()?;
                    if d == 0.0 {
                        return Err("division by zero".into());
                    }
                    v /= d;
                } else if self.eat(b'%') {
                    v %= self.power()?;
                } else {
                    return Ok(v);
                }
            }
        }
        fn power(&mut self) -> Result<f64, String> {
            let base = self.unary()?;
            if self.eat(b'^') {
                Ok(base.powf(self.power()?))
            } else {
                Ok(base)
            }
        }
        fn unary(&mut self) -> Result<f64, String> {
            if self.eat(b'-') {
                return Ok(-self.unary()?);
            }
            if self.eat(b'+') {
                return self.unary();
            }
            self.atom()
        }
        fn atom(&mut self) -> Result<f64, String> {
            self.ws();
            if self.eat(b'(') {
                let v = self.expr()?;
                if !self.eat(b')') {
                    return Err("missing ')'".into());
                }
                return Ok(v);
            }
            let start = self.i;
            if self.s.get(self.i).is_some_and(|c| c.is_ascii_alphabetic()) {
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphabetic()) {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
                if !self.eat(b'(') {
                    return Err(format!("unknown name '{name}'"));
                }
                let mut args = vec![self.expr()?];
                while self.eat(b',') {
                    args.push(self.expr()?);
                }
                if !self.eat(b')') {
                    return Err("missing ')'".into());
                }
                let a = args[0];
                return match (name, args.len()) {
                    ("round", 1) => Ok(a.round()),
                    ("round", 2) => {
                        let f = 10f64.powi(args[1] as i32);
                        Ok((a * f).round() / f)
                    }
                    ("floor", 1) => Ok(a.floor()),
                    ("ceil", 1) => Ok(a.ceil()),
                    ("abs", 1) => Ok(a.abs()),
                    ("min", _) => Ok(args.iter().cloned().fold(f64::INFINITY, f64::min)),
                    ("max", _) => Ok(args.iter().cloned().fold(f64::NEG_INFINITY, f64::max)),
                    _ => Err(format!("unknown function '{name}'")),
                };
            }
            while self
                .s
                .get(self.i)
                .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
            {
                self.i += 1;
            }
            std::str::from_utf8(&self.s[start..self.i])
                .ok()
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| format!("expected a number at position {}", start + 1))
        }
    }
    let mut p = P {
        s: src.as_bytes(),
        i: 0,
    };
    let v = p.expr()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("unexpected text at position {}", p.i + 1));
    }
    Ok(v)
}

/// A number as JSON: whole numbers without a fraction.
pub fn number(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

const FIRST_EN_M: &[&str] = &[
    "James", "John", "Robert", "Michael", "David", "William", "Daniel", "Thomas", "Mark", "Steven",
    "Paul", "Andrew", "Joshua", "Kevin", "Brian", "Ryan", "Jacob", "Eric", "Adam", "Nathan",
    "Peter", "Samuel", "Henry", "Oliver", "Lucas",
];
const FIRST_EN_F: &[&str] = &[
    "Mary", "Linda", "Susan", "Jessica", "Sarah", "Karen", "Emily", "Emma", "Olivia", "Anna",
    "Laura", "Rachel", "Megan", "Hannah", "Grace", "Chloe", "Sophie", "Julia", "Alice", "Lily",
    "Ella", "Amelia", "Claire", "Natalie", "Victoria",
];
const LAST_EN: &[&str] = &[
    "Smith", "Johnson", "Williams", "Brown", "Jones", "Miller", "Davis", "Wilson", "Taylor",
    "Clark", "Lewis", "Walker", "Hall", "Young", "King", "Wright", "Scott", "Green", "Baker",
    "Adams", "Nelson", "Carter", "Mitchell", "Turner", "Parker", "Evans", "Collins", "Stewart",
    "Morris", "Cooper",
];
const FIRST_UK_M: &[&str] = &[
    "Олександр",
    "Андрій",
    "Дмитро",
    "Максим",
    "Іван",
    "Сергій",
    "Богдан",
    "Тарас",
    "Олег",
    "Юрій",
    "Віктор",
    "Микола",
    "Петро",
    "Роман",
    "Василь",
    "Артем",
    "Денис",
    "Ігор",
];
const FIRST_UK_F: &[&str] = &[
    "Олена",
    "Наталія",
    "Ірина",
    "Оксана",
    "Тетяна",
    "Юлія",
    "Марія",
    "Анна",
    "Катерина",
    "Світлана",
    "Людмила",
    "Софія",
    "Дарина",
    "Вікторія",
    "Галина",
    "Ольга",
    "Христина",
];
const LAST_UK: &[(&str, &str)] = &[
    ("Шевченко", "Шевченко"),
    ("Коваленко", "Коваленко"),
    ("Бондаренко", "Бондаренко"),
    ("Ткаченко", "Ткаченко"),
    ("Кравченко", "Кравченко"),
    ("Олійник", "Олійник"),
    ("Мельник", "Мельник"),
    ("Шевчук", "Шевчук"),
    ("Поліщук", "Поліщук"),
    ("Бойко", "Бойко"),
    ("Ковальчук", "Ковальчук"),
    ("Савченко", "Савченко"),
    ("Петренко", "Петренко"),
    ("Марченко", "Марченко"),
    ("Руденко", "Руденко"),
    ("Мороз", "Мороз"),
    ("Лисенко", "Лисенко"),
    ("Павленко", "Павленко"),
    ("Іваненко", "Іваненко"),
    ("Гончаренко", "Гончаренко"),
    ("Кузьменко", "Кузьменко"),
    ("Савчук", "Савчук"),
    ("Сидоренко", "Сидоренко"),
    ("Литвиненко", "Литвиненко"),
    ("Пономаренко", "Пономаренко"),
    ("Ковальов", "Ковальова"),
    ("Захарчук", "Захарчук"),
    ("Романюк", "Романюк"),
];
const DOMAINS: &[&str] = &[
    "gmail.com",
    "outlook.com",
    "yahoo.com",
    "proton.me",
    "icloud.com",
];

/// A made-up person. `locale` is `en` or `uk`; `gender` is `male`,
/// `female` or empty for either.
pub fn fake_person(locale: &str, gender: &str, domain: Option<&str>, rng: &mut Rng) -> Value {
    let male = match gender {
        "male" | "m" => true,
        "female" | "f" => false,
        _ => rng.below(2) == 0,
    };
    let (first, last) = match locale {
        "uk" | "ua" => {
            let first = *rng.pick(if male { FIRST_UK_M } else { FIRST_UK_F });
            let (m, f) = *rng.pick(LAST_UK);
            (first.to_owned(), if male { m } else { f }.to_owned())
        }
        _ => (
            rng.pick(if male { FIRST_EN_M } else { FIRST_EN_F })
                .to_string(),
            rng.pick(LAST_EN).to_string(),
        ),
    };
    let year = 2026 - rng.range(18, 60);
    let month = rng.range(1, 12);
    let day = rng.range(1, 28);
    let latin_first = translit(&first).to_lowercase();
    let latin_last = translit(&last).to_lowercase();
    let sep = *rng.pick(&[".", "_", ""]);
    let login = match rng.below(3) {
        0 => format!("{latin_first}{sep}{latin_last}{}", year % 100),
        1 => format!(
            "{}{sep}{latin_last}{}",
            &latin_first[..1],
            rng.range(1, 999)
        ),
        _ => format!("{latin_last}{sep}{latin_first}{}", rng.range(10, 99)),
    };
    let domain = domain
        .map(str::to_owned)
        .unwrap_or_else(|| rng.pick(DOMAINS).to_string());
    let password = format!(
        "{}{}{}{}",
        random_string(1, "upper", rng),
        random_string(7, "alnum", rng),
        random_string(2, "digits", rng),
        rng.pick(&['!', '#', '$', '%', '&', '*', '?', '@'])
    );
    let phone = match locale {
        "uk" | "ua" => format!(
            "+380{}{}",
            rng.pick(&[
                "50", "63", "66", "67", "68", "73", "93", "95", "96", "97", "98", "99"
            ]),
            random_string(7, "digits", rng)
        ),
        _ => format!(
            "+1{}{}",
            rng.range(201, 989),
            random_string(7, "digits", rng)
        ),
    };
    json!({
        "firstName": first,
        "lastName": last,
        "fullName": format!("{first} {last}"),
        "gender": if male { "male" } else { "female" },
        "login": login,
        "email": format!("{login}@{domain}"),
        "password": password,
        "birthday": format!("{year:04}-{month:02}-{day:02}"),
        "birthYear": year,
        "birthMonth": month,
        "birthDay": day,
        "phone": phone,
    })
}

/// A small JSONPath: `$.a.b`, `$['a b']`, `$.list[0]`, `$.list[-1]`,
/// `$.list[*].name`, `$..name` (any depth). The leading `$` is optional.
pub fn json_path(root: &Value, path: &str) -> Result<Vec<Value>, String> {
    enum Seg {
        Key(String),
        Index(i64),
        All,
        Deep(String),
    }
    let mut segs = Vec::new();
    let p: Vec<char> = path.trim().trim_start_matches('$').chars().collect();
    let mut i = 0;
    let ident = |p: &[char], i: &mut usize| {
        let start = *i;
        while *i < p.len() && p[*i] != '.' && p[*i] != '[' {
            *i += 1;
        }
        p[start..*i].iter().collect::<String>()
    };
    while i < p.len() {
        match p[i] {
            '.' if p.get(i + 1) == Some(&'.') => {
                i += 2;
                let name = ident(&p, &mut i);
                if name.is_empty() {
                    return Err("'..' needs a name after it".into());
                }
                segs.push(Seg::Deep(name));
            }
            '.' => {
                i += 1;
                let name = ident(&p, &mut i);
                segs.push(if name == "*" {
                    Seg::All
                } else {
                    Seg::Key(name)
                });
            }
            '[' => {
                let end = p[i..].iter().position(|c| *c == ']').ok_or("missing ']'")? + i;
                let inner: String = p[i + 1..end].iter().collect();
                let inner = inner.trim();
                segs.push(if inner == "*" {
                    Seg::All
                } else if let Some(q) = inner
                    .strip_prefix('\'')
                    .and_then(|r| r.strip_suffix('\''))
                    .or_else(|| inner.strip_prefix('"').and_then(|r| r.strip_suffix('"')))
                {
                    Seg::Key(q.to_owned())
                } else {
                    Seg::Index(
                        inner
                            .parse()
                            .map_err(|_| format!("bad index '[{inner}]'"))?,
                    )
                });
                i = end + 1;
            }
            _ => {
                let name = ident(&p, &mut i);
                segs.push(Seg::Key(name));
            }
        }
    }
    fn deep(v: &Value, name: &str, out: &mut Vec<Value>) {
        match v {
            Value::Object(m) => {
                if let Some(x) = m.get(name) {
                    out.push(x.clone());
                }
                for x in m.values() {
                    deep(x, name, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| deep(x, name, out)),
            _ => {}
        }
    }
    let mut cur = vec![root.clone()];
    for seg in segs {
        let mut next = Vec::new();
        for v in &cur {
            match (&seg, v) {
                (Seg::Key(k), Value::Object(m)) => next.extend(m.get(k).cloned()),
                (Seg::Index(n), Value::Array(a)) => {
                    let idx = if *n < 0 { a.len() as i64 + n } else { *n };
                    if idx >= 0 {
                        next.extend(a.get(idx as usize).cloned());
                    }
                }
                (Seg::All, Value::Array(a)) => next.extend(a.iter().cloned()),
                (Seg::All, Value::Object(m)) => next.extend(m.values().cloned()),
                (Seg::Deep(name), v) => deep(v, name, &mut next),
                _ => {}
            }
        }
        cur = next;
    }
    Ok(cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spintax_picks_one_option_per_group() {
        let mut rng = Rng::seeded(7);
        for _ in 0..50 {
            let s = spin("{Hi|Hello} {big {red|blue}|small} world\\{x\\}", &mut rng);
            assert!(s.starts_with("Hi ") || s.starts_with("Hello "), "{s}");
            assert!(s.ends_with(" world{x}"), "{s}");
            assert!(!s.contains('|'), "{s}");
        }
        assert_eq!(spin("plain", &mut rng), "plain");
    }

    #[test]
    fn transliterates_ukrainian() {
        assert_eq!(translit("Дмитро Устинов"), "Dmytro Ustynov");
        assert_eq!(translit("Юрій Їжак"), "Yurii Yizhak");
        assert_eq!(translit("Щастя, ЖОВТЕНЬ"), "Shchastia, ZHOVTEN");
    }

    #[test]
    fn evaluates_math() {
        assert_eq!(math("1 + 2 * 3").unwrap(), 7.0);
        assert_eq!(math("(1 + 2) * -3").unwrap(), -9.0);
        assert_eq!(math("2 ^ 3 ^ 2").unwrap(), 512.0);
        assert_eq!(math("round(10 / 3, 2)").unwrap(), 3.33);
        assert_eq!(math("max(1, 7, 3) % 4").unwrap(), 3.0);
        assert!(math("1 / 0").is_err());
        assert!(math("1 +").is_err());
    }

    #[test]
    fn json_path_subset() {
        let v = json!({"a": {"items": [{"n": 1}, {"n": 2}, {"n": 3}]}, "b c": true});
        assert_eq!(json_path(&v, "$.a.items[1].n").unwrap(), vec![json!(2)]);
        assert_eq!(json_path(&v, "a.items[-1].n").unwrap(), vec![json!(3)]);
        assert_eq!(
            json_path(&v, "$.a.items[*].n").unwrap(),
            vec![json!(1), json!(2), json!(3)]
        );
        assert_eq!(json_path(&v, "$..n").unwrap().len(), 3);
        assert_eq!(json_path(&v, "$['b c']").unwrap(), vec![json!(true)]);
        assert!(json_path(&v, "$.nope").unwrap().is_empty());
    }

    #[test]
    fn fake_people_look_real() {
        let mut rng = Rng::seeded(3);
        let p = fake_person("uk", "female", Some("example.com"), &mut rng);
        assert_eq!(p["gender"], "female");
        let email = p["email"].as_str().unwrap();
        assert!(
            email.ends_with("@example.com") && email.is_ascii(),
            "{email}"
        );
        assert!(p["phone"].as_str().unwrap().starts_with("+380"));
        let pw = p["password"].as_str().unwrap();
        assert!(pw.len() >= 10);
    }

    #[test]
    fn url_round_trip_and_uuid() {
        assert_eq!(url_encode("a b/ж"), "a%20b%2F%D0%B6");
        assert_eq!(url_decode("a%20b%2F%D0%B6+c"), "a b/ж c");
        let u = uuid(&mut Rng::seeded(1));
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }
}
