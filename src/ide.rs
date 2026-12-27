//! What an editor asks for: the type of a name, where it is defined and which names can be written.
//! `lower.rs` collects these while checking the code, `lsp.rs` passes them to the editor.
use crate::diag::Span;

/// The name put in place of the cursor while completing a name
pub const CURSOR: &str = "__cursor";

/// A name used in the source. `span` is the expression around the name.
pub struct Note { pub span: Span, pub name: String, pub text: String, pub decl: Option<Span> }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Method = 2, Function = 3, Field = 5, Variable = 6, Type = 7, Module = 9, Keyword = 14, Case = 20, Const = 21 }

#[derive(Clone, Debug)]
pub struct Item { pub label: String, pub kind: Kind, pub detail: String, pub decl: Option<Span>, pub doc: String }

#[derive(Default)]
pub struct Ide { pub notes: Vec<Note>, pub items: Vec<Item> }

impl Ide {
    pub fn add(&mut self, label: &str, kind: Kind, detail: String, decl: Option<Span>, doc: impl Into<String>) {
        if label.contains(['$', '_']) && label.starts_with(['$', '_']) || self.items.iter().any(|i| i.label == label) { return; }
        self.items.push(Item { label: label.into(), kind, detail, decl, doc: doc.into() });
    }
    /// The members of a built-in type or module
    pub fn add_builtins(&mut self, owner: &str) {
        for (sig, doc) in extras(owner) { self.add(name_of(sig), Kind::Method, sig.clone(), None, *doc); }
        for (o, sig, doc) in BUILTINS {
            if *o != owner { continue; }
            let name = name_of(sig);
            let kind = if !sig.contains('(') { Kind::Const } else if owner.starts_with(char::is_uppercase) || matches!(owner, "str" | "float") { Kind::Method } else { Kind::Function };
            self.add(name, kind, sig.to_string(), None, *doc);
        }
    }
}

pub fn name_of(sig: &str) -> &str { sig.split(['(', ':', '<']).next().unwrap() }

/// The methods of a built-in type that are written in the language: signature and description
pub fn extras(owner: &str) -> &'static [(String, &'static str)] {
    use std::sync::OnceLock;
    static ALL: OnceLock<Vec<Vec<(String, &'static str)>>> = OnceLock::new();
    let all = ALL.get_or_init(|| crate::lower::EXTRA.iter().map(|(_, text)| {
        let (mut out, mut doc) = (vec![], "");
        for l in text.lines() {
            if let Some(d) = l.strip_prefix("/// ") { if doc.is_empty() { doc = d; } continue; }
            if let Some(f) = l.strip_prefix("pub fn ") { out.push((method_sig(f), doc)); }
            doc = "";
        }
        out
    }).collect());
    crate::lower::EXTRA.iter().position(|x| x.0 == owner).map_or(&[], |i| &all[i])
}
/// Leaves out the first parameter and the body: `take<T>(list: List<T>, n: int) -> List<T> {` becomes `take(n: int) -> List<T>`.
fn method_sig(f: &str) -> String {
    let f = f.split(" => ").next().unwrap().trim_end_matches([' ', '{']);
    let (open, mut depth) = (f.find('(').unwrap(), 0);
    let name = f[..open].split('<').next().unwrap();
    let rest = &f[open + 1..];
    for (i, c) in rest.char_indices() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' if depth == 0 => return format!("{name}({}", &rest[i..]),
            '>' if rest[..i].ends_with('-') => {}
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => return format!("{name}({}", rest[i + 1..].trim_start()),
            _ => {}
        }
    }
    f.to_string()
}

/// All methods or functions of a built-in type or module: signature and description
pub fn members(owner: &str) -> Vec<(String, &'static str)> {
    BUILTINS.iter().filter(|b| b.0 == owner).map(|b| (b.1.to_string(), b.2)).chain(extras(owner).iter().cloned()).collect()
}

/// The signature and description of a built-in name. `owner` is empty if it is not known.
pub fn builtin(owner: &str, name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    BUILTINS.iter().find(|b| (owner.is_empty() || b.0 == owner) && name_of(b.1) == name).copied()
}

/// Owner, signature, description. Those with an empty owner can be called anywhere.
const BUILTINS: &[(&str, &str, &str)] = &[
    ("", "print(value)", "Prints the value and ends the line."),
    ("", "int(x: float) -> int", "Drops the decimal part."),
    ("", "float(x: int) -> float", "Converts an int to a float."),
    ("", "byte(x: int) -> byte", "Converts a number from 0 to 255 to a byte."),
    ("", "input(question: str = \"\") -> str?", "Asks a question and gives the answer, or none if the input has ended."),
    ("", "stop(message: str)", "Stops the program with a message."),
    ("", "assert(ok: bool)", "Stops the program if the condition is false. Used in tests."),
    ("", "Shared(value: T) -> Shared<T>", "Lets several tasks change the same value."),
    ("", "Channel() -> Channel<T>", "Sends messages between tasks."),
    ("", "Ptr() -> Ptr", "An address that comes from C. Only used with C libraries."),

    ("str", "len() -> int", "Number of characters."),
    ("str", "byte_len() -> int", "Number of bytes in memory."),
    ("str", "is_empty() -> bool", "Is it empty?"),
    ("str", "contains(text: str) -> bool", "Does it contain this text?"),
    ("str", "starts_with(text: str) -> bool", "Does it start with this?"),
    ("str", "ends_with(text: str) -> bool", "Does it end with this?"),
    ("str", "trim() -> str", "Removes spaces from both ends."),
    ("str", "to_upper(lang: str) -> str", "Converts to upper case. For the Turkish rules: to_upper(\"tr\")"),
    ("str", "to_lower(lang: str) -> str", "Converts to lower case. For the Turkish rules: to_lower(\"tr\")"),
    ("str", "replace(old: str, new: str) -> str", "Replaces every occurrence."),
    ("str", "to_int() -> int!", "Converts to int, fails if it is not a number."),
    ("str", "to_float() -> float!", "Converts to float, fails if it is not a number."),
    ("str", "lines() -> List<str>", "Splits into lines."),
    ("str", "chars() -> List<str>", "Splits into characters."),
    ("str", "split(by: str) -> List<str>", "Splits at the given text."),
    ("str", "clone() -> str", "Returns a copy."),

    ("float", "round(digits: int = 0) -> float", "Rounds to the given number of decimal places."),
    ("float", "clone() -> float", "Returns a copy."),

    ("List", "len() -> int", "Number of items."),
    ("List", "is_empty() -> bool", "Is it empty?"),
    ("List", "push(value: T)", "Adds to the end."),
    ("List", "pop() -> T?", "Removes and returns the last item."),
    ("List", "insert(index: int, value: T)", "Inserts at the given position."),
    ("List", "remove(index: int) -> T", "Removes and returns the item at the given position."),
    ("List", "clear()", "Removes all items."),
    ("List", "sort()", "Sorts the list itself, smallest first."),
    ("List", "sorted() -> List<T>", "Returns a sorted copy."),
    ("List", "reverse()", "Reverses the list itself."),
    ("List", "swap(a: int, b: int)", "Swaps two items."),
    ("List", "get(index: int) -> T?", "Returns none if there is no item at that position."),
    ("List", "first() -> T?", "The first item."),
    ("List", "last() -> T?", "The last item."),
    ("List", "contains(value: T) -> bool", "Is this value in the list?"),
    ("List", "join(between: str) -> str", "Joins the strings with this text between them."),
    ("List", "map(f: fn(T) -> U) -> List<U>", "Transforms each item: items.map(x => x * 2)"),
    ("List", "filter(f: fn(T) -> bool) -> List<T>", "Keeps the items that match: items.filter(x => x > 3)"),
    ("List", "count(f: fn(T) -> bool) -> int", "Counts the matches."),
    ("List", "sum() -> T", "Adds up the numbers."),
    ("List", "any(f: fn(T) -> bool) -> bool", "Does at least one item match?"),
    ("List", "all(f: fn(T) -> bool) -> bool", "Do all of them match?"),
    ("List", "find(f: fn(T) -> bool) -> T?", "The first item that matches."),
    ("List", "fold(start: U, f: fn(U, T) -> U) -> U", "Combines the items into one value: items.fold(0, (a, x) => a + x)"),
    ("List", "min() -> T?", "The smallest item."),
    ("List", "max() -> T?", "The largest item."),
    ("List", "parallel_map(f: fn(T) -> U) -> List<U>", "Same as map, but spreads the work over all cores."),
    ("List", "clone() -> List<T>", "Returns a copy."),

    ("Map", "len() -> int", "Number of entries."),
    ("Map", "is_empty() -> bool", "Is it empty?"),
    ("Map", "contains(key: K) -> bool", "Is this key present?"),
    ("Map", "get(key: K) -> V?", "Returns none if the key is missing."),
    ("Map", "remove(key: K) -> V?", "Removes the entry and returns its value."),
    ("Map", "clear()", "Removes all entries."),
    ("Map", "keys() -> List<K>", "The keys, in insertion order."),
    ("Map", "values() -> List<V>", "The values, in insertion order."),
    ("Map", "map(f: fn(K, V) -> U) -> List<U>", "Transforms each entry: ages.map((name, age) => age)"),
    ("Map", "filter(f: fn(K, V) -> bool)", "Keeps the entries that match, followed by count or map."),
    ("Map", "count(f: fn(K, V) -> bool) -> int", "Counts the matches."),
    ("Map", "any(f: fn(K, V) -> bool) -> bool", "Does at least one entry match?"),
    ("Map", "all(f: fn(K, V) -> bool) -> bool", "Do all of them match?"),
    ("Map", "clone() -> Map<K, V>", "Returns a copy."),

    ("Set", "len() -> int", "Number of items."),
    ("Set", "is_empty() -> bool", "Is it empty?"),
    ("Set", "contains(item: T) -> bool", "Is this item in the Set?"),
    ("Set", "add(item: T) -> bool", "Puts the item in. Returns false if it was already there."),
    ("Set", "remove(item: T) -> bool", "Takes the item out. Returns false if it was not there."),
    ("Set", "clear()", "Removes all items."),
    ("Set", "to_list() -> List<T>", "The items, in insertion order."),
    ("Set", "map(f: fn(T) -> U) -> List<U>", "Transforms each item: names.map(n => n.len())"),
    ("Set", "filter(f: fn(T) -> bool) -> List<T>", "The items that match, as a list."),
    ("Set", "count(f: fn(T) -> bool) -> int", "Counts the matches."),
    ("Set", "any(f: fn(T) -> bool) -> bool", "Does at least one item match?"),
    ("Set", "all(f: fn(T) -> bool) -> bool", "Do all of them match?"),
    ("Set", "clone() -> Set<T>", "Returns a copy."),

    ("Task", "wait() -> T", "Waits for the task to finish and returns its result."),
    ("Task", "is_done() -> bool", "Is the task finished?"),
    ("Task", "clone() -> Task<T>", "A second handle to the same task."),
    ("Shared", "get() -> T", "A copy of the value inside."),
    ("Shared", "set(value: T)", "Replaces the value inside."),
    ("Shared", "with(f: fn(mut T) -> U) -> U", "Locks the value and works on it: total.with(mut n => n += 1)"),
    ("Shared", "clone() -> Shared<T>", "A second owner that shares the same value."),
    ("Channel", "send(value: T)", "Puts a value into the channel."),
    ("Channel", "receive() -> T?", "Waits for a value, returns none if the channel is closed."),
    ("Channel", "close()", "Closes the channel, anyone waiting is released."),
    ("Channel", "clone() -> Channel<T>", "A second handle to the same channel."),
    ("Ptr", "is_null() -> bool", "Is the address null?"),
    ("Ptr", "clone() -> Ptr", "Returns a copy."),

    ("cli", "parse() -> T", "Reads the program's arguments into a struct: let args: Args = cli.parse()"),
    ("cli", "parse_from(args: List<str>) -> T!", "Same as parse, but reads the given list and does not end the program."),
    ("json", "parse(text: str) -> T!", "The target type is written: let user: User = json.parse(text)?"),
    ("json", "stringify(value: T) -> str", "Converts the value to json on one line."),
    ("json", "pretty(value: T) -> str", "Converts the value to readable json."),
    ("json", "value(value: T) -> json.Value", "Turns anything into a json.Value, to mix types: let body = [\"id\": json.value(1), \"name\": json.value(\"Ada\")]"),
    ("json", "schema(type: T) -> json.Value", "Describes the form of a type as a json schema, with its /// lines: json.schema(User). In a function with <T> it can also be json.schema(T)."),
    ("csv", "parse(text: str, separator: str = \",\") -> List<T>!", "Structs and maps are filled by the names in the first row: let users: List<User> = csv.parse(text)? For List<List<str>> and tuples every row counts."),
    ("csv", "stringify(rows: List<T>, separator: str = \",\") -> str", "Writes rows as csv. For structs and maps the names come first."),
    ("toml", "parse(text: str) -> T!", "Reads a settings file: let settings: Settings = toml.parse(fs.read(\"app.toml\")?)?"),
    ("toml", "stringify(value: T) -> str", "Converts a struct or a map to toml."),
    ("yaml", "parse(text: str) -> T!", "Reads yaml: let settings: Settings = yaml.parse(text)?"),
    ("yaml", "stringify(value: T) -> str", "Converts the value to yaml."),
];
