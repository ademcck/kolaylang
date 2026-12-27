# Kolay for language models

This file is for AI tools that write Kolay. It holds the whole language and every library function in one place. Give it to the model as a whole. People will find [the guide](guide.md) easier.

Kolay is a new language, so do not guess from other languages. If something is not in this file, it does not exist. Files end with `.kly`.

## How to work

1. Write the program.
2. Run `kolay check main.kly --json`. Each error has a line, a message and usually a `help` or a ready `fix`. Correct all of them and check again. An empty list means that there are no errors.
3. Run `kolay run main.kly`, with arguments `kolay run main.kly add milk`. `kolay test main.kly` runs the `test` blocks.
4. Run `kolay fmt main.kly` at the end.

`kolay doc http` explains a library, `kolay doc List` a type.

## Rules that are different from what you expect

- The file runs from top to bottom. There is **no `main` function**. A function named `main` is never called on its own.
- One statement per line. There is **no `;`**, not even between two statements on one line.
- Comments are `// ...` only. `/* */` does not exist.
- Built-in libraries are **never imported**: write `json.parse(...)` directly. `import name` is only for your own files and for packages.
- Text is joined only with `"{a}{b}"`. `+` and `+=` do not work on text. There are no format codes inside `{}`, use `"{x.format(2)}"` or `"{n}".pad_left(3)`.
- A literal `{` in text is written `\{`, only the empty `{}` stays as it is. This matters for json, css and code inside text. In `r"..."` and `r"""..."""` nothing is special and `{x}` is not replaced.
- `print` takes exactly one value: `print("{a} {b}")`.
- Fields are always named when a struct is made: `User(name: "Ada")`. An enum case always has its type in front: `Color.red`.
- `T?` may be missing, `T!` may be an error. Both have to be handled with `?`, `or`, `match`, or `if let` (only for `T?`). A check such as `if x != none` does not unwrap `x`, and a `T!` is never `none`.
- Return and pass plain values where `T?` or `T!` is expected. `some(...)`, `ok(...)` and `err(...)` exist **only in `match` patterns**. An error is made with `fail "message"`.
- `int` and `float` variables are not mixed: `float(n) * 1.5`. A constant such as `2` fits both. `int / int` drops the decimals.
- Lists, maps, sets and what contains them have one owner. `let b = a` moves `a`. Write `a.clone()` if both are needed.
- **Functions do not see the variables of the main file**, not even a `Shared`. Pass them as parameters: `fn add(total: Shared<int>, n: int)`, called with `add(total, 5)`. Only a `const LIMIT = 10` is seen everywhere. Short functions such as `x => x + n` do see the variables around them.
- A name cannot be defined twice in the same block.
- `&&`, `||` and `!` are the logical operators. `or` only gives a value to use when one is missing or failed.

## The language in one program

```rust
/// A comment for documentation
struct Item {
    name: str
    price: float
    tags: List<str> = []

    fn total(self, count: int) -> float => self.price * float(count)
    fn rename(mut self, name: str) { self.name = name }
}

enum Order {
    waiting
    sent(day: int)
    failed(reason: str)
}

fn describe(o: Order) -> str => match o {
    Order.waiting => "waiting"
    Order.sent(day) if day == 0 => "sent today"
    Order.sent(day) => "sent {day} days ago"
    Order.failed(reason) => "failed: {reason}"
}

fn parse_price(text: str) -> float! {
    let price = text.trim().to_float()?
    if price < 0.0 { fail "a price cannot be negative: {price}" }
    return price
}

let mut pen = Item(name: "pen", price: 1.5)
pen.rename("blue pen")
print("{pen.name}: {pen.total(3).format(2)}")      // -> blue pen: 4.50
print(describe(Order.sent(2)))                      // -> sent 2 days ago
print(parse_price("-1") or 0.0)                     // -> 0.0

match parse_price("abc") {
    ok(price) => print(price)
    err(e) => print("not a price")                  // -> not a price
}

let words = "the cat and the dog".words()
let counts = words.counts().sorted_by((word, n) => n, down: true)
for word, n in counts {
    if n > 1 { print("{word}: {n}") }               // -> the: 2
}
```

## Syntax

**Variables and types.** `let x = 1`, `let mut x = 1`, `let x: int? = none`, `let (a, b) = pair`, `const MAX = 10`. The types are `int`, `float`, `bool`, `str`, `byte`, `List<T>`, `Map<K, V>`, `Set<T>`, `(A, B)`, `T?`, `T!`, `T!MyError`, `fn(A) -> B`. The type of `let` is found on its own, except for empty collections and for `parse` functions:

```rust
let mut names: List<str> = []
let mut ages: Map<str, int> = [:]
let mut seen: Set<int> = []
names.push("Ada")
ages["Ada"] = 36                                    // adds or replaces
ages["Bob"] = (ages.get("Bob") or 0) + 1            // counts up, also the first time
seen.add(5)
print("{names} {ages} {seen}")                      // -> ["Ada"] ["Ada": 36, "Bob": 1] Set([5])
print(ages.contains("Cleo"))                        // -> false
```

`list[i]` and `map[key]` stop the program if there is nothing there, `get` gives a `T?`. There are no negative indexes, use `last()` or `slice(-3)`. Text has no index, use `slice(0, 1)` or `chars()`.

**Control flow.** Braces are always needed, parentheses around the condition are not.

```rust
for i in 0..3 { print(i) }                          // 0, 1, 2. With 0..=3 also 3
// -> 0
// -> 1
// -> 2
for i, name in ["Ada", "Bob"] { print("{i} {name}") }
// -> 0 Ada
// -> 1 Bob
for n in (0..10).step(5).reversed() { print(n) }
// -> 5
// -> 0

let mut numbers = [1, 2, 3]
for mut n in numbers { n *= 10 }
print(numbers)                                      // -> [10, 20, 30]
print(numbers[1..])                                 // -> [20, 30]

let mut left = 3
while left > 0 {
    left -= 1
    if left == 1 { break }
}

let size = if left > 5 { "big" } else { "small" }
let kind = match left {
    0 | 1 => "few"
    n if n > 100 => {
        let hundreds = n / 100
        "{hundreds} hundred"                        // the last line of a branch is its value
    }
    _ => "some"
}
print("{size} {kind}")                              // -> small few
```

`match` has no range patterns, use `n if n < 10`. For an endless loop write `while true { }`.

**Functions.** Parameter types and the return type are always written. A function without `->` returns nothing. A body in braces needs `return`, one expression can follow `=>`.

```rust
fn area(width: float, height: float = 1.0) -> float => width * height
fn first_long(words: List<str>, size: int) -> str? {
    for w in words { if w.len() >= size { return w } }
    return none
}
fn apply(f: fn(int) -> int, n: int) -> int => f(n)

print(area(2.0, height: 3.0))                       // -> 6.0
print(first_long(["a", "bcd"], 3) or "nothing")     // -> bcd
print(apply(n => n * 2, 21))                        // -> 42
```

**Missing values and errors.**

```rust
struct User { name: str, email: str? = none }
fn load(id: int) -> User! {
    if id != 1 { fail "there is no user {id}" }
    return User(name: "Ada", email: "ada@example.com")
}
fn mail_of(id: int) -> str! {
    let user = load(id)?                            // passes the error on
    let mail = user.email or fail "no address"      // turns a missing value into an error
    return mail.to_lower()
}
print(mail_of(1)?)                                  // -> ada@example.com
print(mail_of(2))                                   // -> error: there is no user 2

let user = load(1)?
if let mail = user.email && mail.contains("@") { print("has mail") }   // -> has mail

for id in [1, 2] {
    let u = load(id) or continue                    // also: or return, or break
    print(u.name)                                   // -> Ada
}
for text in ["x", "7"] {
    let n = text.to_int() or {                      // several lines: leave, or give a value in the last line
        print("{text} is not a number")             // -> x is not a number
        continue
    }
    print(n + 1)                                    // -> 8
}
let all = ["1", "2"].map(t => t.to_int()?)          // stops at the first error
print(all.sum())                                    // -> 3
```

`T?!` can fail and can also be missing, so it is unwrapped twice: `let line = c.read_line()? or break`, or without passing on the error `let line = (c.read_line() or none) or break`.

At the top of the main file `?` prints the error and ends the program with code 1. A failure that nobody handles does not compile. Going past a list, dividing by zero and number overflow stop the program and cannot be caught.

**Ownership.** A parameter reads the value by default. `mut` changes the value of the caller and is also written in the call. `take` keeps it.

```rust
struct Team { name: str, members: List<str> = [] }
fn size(t: Team) -> int => t.members.len()
fn join(mut t: Team, name: str) => t.members.push(name)
fn longest(teams: List<Team>) -> Team? {
    let mut best: Team? = none
    for t in teams {
        if let b = best && size(b) >= size(t) { continue }
        best = t.clone()                            // a borrowed value has to be copied to keep it
    }
    return best
}

let mut a = Team(name: "red")
join(mut a, "Ada")                                  // 'mut' in the call
a.members.push("Bob")                               // methods need no mark
let teams = [a.clone(), Team(name: "blue")]
print("{size(a)} {longest(teams)?.name}")           // -> 2 red
if let t = teams.find(t => t.name == "blue") { print(t.members.len()) }   // -> 0
print(teams.first()?.members.len())                 // -> 2
```

- Structs made only of numbers, `bool` and `str` are copied, never moved.
- `first`, `last`, `get` and `find` copy a small item (the kind above). Any other item stays in its list or map, and you look at it there: `if let t = teams.find(...) { ... }`, `match`, `teams.first()?.name`, or `(teams.first() or return).name`. To keep it under a name, copy it: `let t = teams.find(...).clone()?`.
- A list cannot be changed while a loop goes over it. Collect the changes first, or use `remove_if`.
- `map` needs a function that gives a value. Use `for` if you only want to do something.

**Traits and type parameters.** There is no inheritance and no `impl` block. The methods are inside the type. A field has no `mut`, it can be changed when the variable is `let mut`.

```rust
trait Shape {
    fn area(self) -> float
    fn text(self) -> str => "area {self.area()}"
}
struct Square: Shape {
    side: float
    fn area(self) -> float => self.side * self.side
}
struct Circle: Shape {
    r: float
    fn area(self) -> float => math.pi * self.r.pow(2.0)
}
let shapes: List<Shape> = [Square(side: 2.0), Circle(r: 1.0)]
for s in shapes { print(s.area().round(1)) }
// -> 4.0
// -> 3.1

struct Stack<T> {
    items: List<T> = []
    fn push(mut self, take item: T) => self.items.push(item)
}
fn largest<T: Ord>(a: T, b: T) -> T => if a > b { a } else { b }
let mut s: Stack<int> = Stack()
s.push(largest(3, 9))
print(s.items)                                      // -> [9]
```

The bounds are `Num`, `Ord`, `Key` and your own traits, joined with `+`.

**Tests, files and tasks.**

```rust
fn double(n: int) -> int => n * 2
test "double" { assert(double(2) == 4) }

let task = spawn double(21)
print(task.wait())                                  // -> 42
let total = Shared(0)
[1, 2, 3].parallel_map(n => total.with(mut t => t += n))
print(total.get())                                  // -> 6
```

A task with a name is waited for at the end of its block, so `let t = spawn work(x)` in a loop runs one after the other. To let them run at the same time write only `spawn work(x)`, or keep them in a list that was made before the loop.

There is no `async` and no `await`. In a file `tools.kly`, `pub fn` can be used from others with `import tools` and `tools.half(4)`.

## Common tasks

```rust
struct Task { id: int, title: str, done: bool = false }

// json, straight into your own types. The type is written on the left.
let tasks: List<Task> = json.parse(r"""[{"id": 1, "title": "write"}]""")?
print(json.stringify(tasks[0]))                     // -> {"id":1,"title":"write","done":false}
// json of an unknown form
let data: json.Value = json.parse(r"""{"user": {"name": "Ada"}}""")?
print(data.get("user.name").to_text() or "?")       // -> Ada

// files
fs.write("a.txt", "one\ntwo\n")?
for line in fs.lines("a.txt")? { print(line.to_upper()) }
// -> ONE
// -> TWO
fs.remove("a.txt")?

// a database. {values} are sent safely, do not put quotes around them
let db = sqlite.open(":memory:")?
db.run("create table tasks (id integer primary key, title text, done int)")?
db.insert("tasks", tasks[0])?
let id = 1
let found: List<Task> = db.query("select * from tasks where id = {id}")?
print(found.len())                                  // -> 1

// search patterns are written with r"..."
print(re.find_all(r"\d+", "3 cats, 12 dogs").map(m => m.text))   // -> ["3", "12"]
```

```rust
// asking the internet
struct Repo { full_name: str, stargazers_count: int }
let r = http.get("https://api.github.com/repos/rust-lang/rust", headers: ["User-Agent": "demo"])?.check()?
let repo: Repo = json.parse(r.body)?
print("{repo.full_name} {repo.stargazers_count}")
```

```rust
// a web server. The handler returns text or an http.Response
struct Note { id: int, text: str }
let notes: Shared<List<Note>> = Shared([])
http.serve(8080, req => {
    if req.method == "POST" && req.path == "/notes" {
        let id = notes.with(mut list => {
            list.push(Note(id: list.len() + 1, text: req.body))
            list.len()
        })
        return http.json(json.stringify(id), status: 201)
    }
    if let found = req.route("/notes/:id") {
        let id = found["id"].to_int() or 0
        for n in notes.get() { if n.id == id { return http.json(json.stringify(n)) } }
    }
    return http.Response(body: "not found", status: 404)
})?
```

```rust
/// A command line program. The struct describes the arguments, --help is made on its own
struct Args {
    /// The file to read
    file: str
    /// How many lines to show
    lines: int = 10
}
let args: Args = cli.parse()
for line in fs.lines(args.file)?.take(args.lines) { print(line) }
```

With `cli.parse`, fields without a default are given by place and the others by name: `kolay run head.kly notes.txt --lines 5`. For the plain list use `env.args()`. It does not hold the name of the program, so `args[0]` is already the first argument.

## Not in the language

| You may want to write | Write |
|---|---|
| `fn main() { ... }` | the statements directly, at the top level. A `main` that is never called is an error |
| `x++` | `x += 1` |
| `a ? b : c` | `if a { b } else { c }` |
| `a and b`, `not a` | `a && b`, `!a` |
| `null`, `nil`, `None` | `none` |
| `"a" + b`, `s += "x"` | `"a{b}"`, `s = "{s}x"`. For many pieces, collect a list and `join("")` |
| `str(x)`, `x.to_string()` | `"{x}"` |
| `len(xs)`, `xs.length` | `xs.len()` |
| `max(a, b)` | `math.max(a, b)`, for a list `xs.max()` |
| `x as float` | `float(x)` |
| `User { name: "a" }`, `new User("a")` | `User(name: "a")` |
| `[x * 2 for x in xs]`, `xs.iter().map(..).collect()` | `xs.map(x => x * 2)` |
| `\|x\| x + 1`, `lambda x: x + 1` | `x => x + 1` |
| `[0] * 5`, `[0; 5]` | `(0..5).map(i => 0)` |
| `(a, b) = (b, a)` | `let old = a`, `a = b`, `b = old`. In a list `xs.swap(i, j)` |
| `try { } catch { }` | `match f() { ok(v) => ... err(e) => ... }` or `f() or x` |
| `throw`, `raise`, `panic` | `fail "..."` in a function with `!`, or `stop("...")` to end the program |
| `Ok(x)`, `Some(x)` as a result | `x` |
| `a << 2`, `a & b` | `a.shift_left(2)`, `a.bit_and(b)` |
| `switch`, `case` | `match` |
| `loop { }`, `do { } while` | `while true { }` with `break` |
| `class B extends A`, `impl A for B` | `struct B: A { ... }` with a trait `A` |

## All functions

`T!` can fail, `T?` can be missing. Arguments with `=` can be left out and given by name. Functions of a type are called on a value: `text.trim()`.

<!-- written by tests/run.py -->

### Everywhere

```
print(value)
int(x: float) -> int
float(x: int) -> float
byte(x: int) -> byte
input(question: str = "") -> str?
stop(message: str)
assert(ok: bool)
Shared(value: T) -> Shared<T>
Channel() -> Channel<T>
Ptr() -> Ptr
```

### `str`

```
len() -> int
byte_len() -> int
is_empty() -> bool
contains(text: str) -> bool
starts_with(text: str) -> bool
ends_with(text: str) -> bool
trim() -> str
to_upper(lang: str) -> str
to_lower(lang: str) -> str
replace(old: str, new: str) -> str
to_int() -> int!
to_float() -> float!
lines() -> List<str>
chars() -> List<str>
split(by: str) -> List<str>
clone() -> str
slice(from: int, to: int? = none) -> str
index_of(part: str) -> int?
last_index_of(part: str) -> int?
count_of(part: str) -> int
repeat(times: int) -> str
pad_left(width: int, with: str = " ") -> str
pad_right(width: int, with: str = " ") -> str
center(width: int, with: str = " ") -> str
strip(chars: str = "") -> str
trim_start(chars: str = "") -> str
trim_end(chars: str = "") -> str
remove_prefix(start: str) -> str
remove_suffix(end: str) -> str
capitalize() -> str
title() -> str
words() -> List<str>
split_once(by: str) -> (str, str)?
replace_first(old: str, new: str) -> str
reversed() -> str
is_digits() -> bool
is_letters() -> bool
is_blank() -> bool
equals_ignore_case(other: str) -> bool
code() -> int
to_bytes() -> List<byte>
```

### `int`

```
abs() -> int
pow(power: int) -> int
clamp(low: int, high: int) -> int
group(with: str = ",") -> str
to_base(base: int) -> str
to_char() -> str!
bit_and(other: int) -> int
bit_or(other: int) -> int
bit_xor(other: int) -> int
bit_not() -> int
shift_left(count: int) -> int
shift_right(count: int) -> int
count_ones() -> int
```

### `float`

```
round(digits: int = 0) -> float
clone() -> float
floor() -> float
ceil() -> float
abs() -> float
pow(power: float) -> float
clamp(low: float, high: float) -> float
is_nan() -> bool
format(digits: int, group: str = "", point: str = ".") -> str
```

### `List`

```
len() -> int
is_empty() -> bool
push(value: T)
pop() -> T?
insert(index: int, value: T)
remove(index: int) -> T
clear()
sort()
sorted() -> List<T>
reverse()
swap(a: int, b: int)
get(index: int) -> T?
first() -> T?
last() -> T?
contains(value: T) -> bool
join(between: str) -> str
map(f: fn(T) -> U) -> List<U>
filter(f: fn(T) -> bool) -> List<T>
count(f: fn(T) -> bool) -> int
sum() -> T
any(f: fn(T) -> bool) -> bool
all(f: fn(T) -> bool) -> bool
find(f: fn(T) -> bool) -> T?
fold(start: U, f: fn(U, T) -> U) -> U
min() -> T?
max() -> T?
parallel_map(f: fn(T) -> U) -> List<U>
clone() -> List<T>
take(count: int) -> List<T>
skip(count: int) -> List<T>
slice(from: int, to: int? = none) -> List<T>
extend(items: List<T>)
remove_if(f: fn(T) -> bool)
sort_by(f: fn(T) -> K, down: bool = false)
sorted_by(f: fn(T) -> K, down: bool = false) -> List<T>
reversed() -> List<T>
index_of(value: T) -> int?
position(f: fn(T) -> bool) -> int?
min_by(f: fn(T) -> K) -> T?
max_by(f: fn(T) -> K) -> T?
unique() -> List<K>
to_set() -> Set<K>
counts() -> Map<K, int>
group_by(f: fn(T) -> K) -> Map<K, List<T>>
to_map(f: fn(T) -> K) -> Map<K, T>
partition(f: fn(T) -> bool) -> (List<T>, List<T>)
chunks(size: int) -> List<List<T>>
zip(other: List<U>) -> List<(T, U)>
flat_map(f: fn(T) -> List<U>) -> List<U>
average() -> float
to_text() -> str!
to_hex() -> str
```

### `Map`

```
len() -> int
is_empty() -> bool
contains(key: K) -> bool
get(key: K) -> V?
remove(key: K) -> V?
clear()
keys() -> List<K>
values() -> List<V>
map(f: fn(K, V) -> U) -> List<U>
filter(f: fn(K, V) -> bool)
count(f: fn(K, V) -> bool) -> int
any(f: fn(K, V) -> bool) -> bool
all(f: fn(K, V) -> bool) -> bool
clone() -> Map<K, V>
merge(other: Map<K, V>)
to_list() -> List<(K, V)>
sorted_by(f: fn(K, V) -> O, down: bool = false) -> Map<K, V>
```

### `Set`

```
len() -> int
is_empty() -> bool
contains(item: T) -> bool
add(item: T) -> bool
remove(item: T) -> bool
clear()
to_list() -> List<T>
map(f: fn(T) -> U) -> List<U>
filter(f: fn(T) -> bool) -> List<T>
count(f: fn(T) -> bool) -> int
any(f: fn(T) -> bool) -> bool
all(f: fn(T) -> bool) -> bool
clone() -> Set<T>
union(other: Set<T>) -> Set<T>
common(other: Set<T>) -> Set<T>
minus(other: Set<T>) -> Set<T>
is_part_of(other: Set<T>) -> bool
```

### `Task`

```
wait() -> T
is_done() -> bool
clone() -> Task<T>
```

### `Shared`

```
get() -> T
set(value: T)
with(f: fn(mut T) -> U) -> U
clone() -> Shared<T>
```

### `Channel`

```
send(value: T)
receive() -> T?
close()
clone() -> Channel<T>
```

### `Ptr`

```
is_null() -> bool
clone() -> Ptr
```

### `base64`

```
base64.encode(text: str, url: bool = false) -> str
base64.decode(text: str) -> str!
base64.encode_bytes(data: List<byte>, url: bool = false) -> str
base64.decode_bytes(text: str) -> List<byte>!
```

### `browser`

```
struct browser.Page
    id: str
    .go(self, url: str) -> void!
    .click(self, element: str) -> void!
    .double_click(self, element: str) -> void!
    .hover(self, element: str) -> void!
    .fill(self, element: str, text: str) -> void!
    .press(self, key: str) -> void!
    .choose(self, element: str, option: str) -> void!
    .upload(self, element: str, files: List<str>) -> void!
    .text(self, element: str = "body") -> str!
    .texts(self, element: str) -> List<str>!
    .value(self, element: str) -> str!
    .has(self, element: str) -> bool!
    .wait(self, element: str, seconds: float = 10.0) -> void!
    .wait_gone(self, element: str, seconds: float = 10.0) -> void!
    .read(self) -> html.Element!
    .html(self) -> str!
    .title(self) -> str!
    .url(self) -> str!
    .run(self, js: str) -> json.Value!
    .back(self) -> void!
    .reload(self) -> void!
    .screenshot(self, path: str, full: bool = false) -> void!
    .pdf(self, path: str) -> void!
    .resize(self, width: int, height: int) -> void!
    .cookies(self) -> Map<str, str>!
    .tab(self, url: str = "about:blank") -> Page!
    .close(self) -> void!
browser.open(url: str = "about:blank", visible: bool = false, profile: str = "", path: str = "", options: List<str> = []) -> Page!
```

### `bytes`

```
bytes.from_hex(text: str) -> List<byte>!
bytes.from_int(n: int, size: int = 8, big: bool = false) -> List<byte>
bytes.to_int(data: List<byte>, at: int = 0, size: int = 8, big: bool = false, signed: bool = false) -> int!
bytes.from_float(x: float, size: int = 8, big: bool = false) -> List<byte>
bytes.to_float(data: List<byte>, at: int = 0, size: int = 8, big: bool = false) -> float!
```

### `cli`

```
cli.parse() -> T
cli.parse_from(args: List<str>) -> T!
```

### `console`

```
console.write(text: str)
console.error(text: str)
console.ask(question: str = "") -> str?
console.password(question: str = "Password: ") -> str?
console.confirm(question: str, default: bool = false) -> bool
console.read_all() -> str!
console.lines() -> List<str>!
console.style(text: str, style: str) -> str
console.table(rows: List<List<str>>, header: List<str> = []) -> str
console.is_screen() -> bool
console.width() -> int
console.clear()
```

### `crypto`

```
crypto.hash_password(password: str) -> str
crypto.check_password(password: str, stored: str) -> bool
crypto.token(bytes: int = 32) -> str
crypto.code(digits: int = 6) -> str
crypto.random_bytes(count: int) -> List<byte>
crypto.new_key() -> str
crypto.encrypt(text: str, key: str) -> str!
crypto.decrypt(secret: str, key: str) -> str!
crypto.encrypt_bytes(data: List<byte>, key: str) -> str!
crypto.decrypt_bytes(secret: str, key: str) -> List<byte>!
crypto.encrypt_with_password(text: str, password: str) -> str
crypto.decrypt_with_password(secret: str, password: str) -> str!
struct crypto.Keys
    private: str
    public: str
crypto.new_keys() -> Keys
crypto.sign(text: str, private: str) -> str!
crypto.verify(text: str, signature: str, public: str) -> bool
crypto.equals(a: str, b: str) -> bool
```

### `csv`

```
csv.parse(text: str, separator: str = ",") -> List<T>!
csv.stringify(rows: List<T>, separator: str = ",") -> str
```

### `date`

```
struct date.Date
    year: int
    month: int
    day: int
    hour: int = 0
    minute: int = 0
    second: int = 0
    nanosecond: int = 0
    zone: str = "UTC"
    offset: int = 0
    .format(self, pattern: str = "%Y-%m-%d %H:%M:%S") -> str
    .iso(self) -> str
    .unix(self) -> float
    .add(self, days: int = 0, hours: int = 0, minutes: int = 0, seconds: int = 0, weeks: int = 0, months: int = 0, years: int = 0) -> Date
    .to_zone(self, zone: str) -> Date!
    .start_of(self, unit: str) -> Date
    .weekday(self) -> int
    .week(self) -> int
    .day_of_year(self) -> int
    .days_in_month(self) -> int
    .is_before(self, other: Date) -> bool
    .is_after(self, other: Date) -> bool
    .is_same(self, other: Date) -> bool
    .seconds_until(self, other: Date) -> float
    .days_until(self, other: Date) -> int
date.now(zone: str = "") -> Date
date.utc() -> Date
date.today(zone: str = "") -> Date
date.new(year: int, month: int, day: int, hour: int = 0, minute: int = 0, second: int = 0, zone: str = "") -> Date!
date.parse(text: str, pattern: str = "", zone: str = "") -> Date!
date.from_unix(seconds: float, zone: str = "") -> Date
date.duration(seconds: float) -> str
```

### `env`

```
env.args() -> List<str>
env.get(name: str) -> str?
env.set(name: str, value: str)
env.all() -> Map<str, str>
env.load() -> int!
env.os() -> str
env.arch() -> str
env.cores() -> int
env.home() -> str?
env.pid() -> int
```

### `fs`

```
struct fs.Info
    path: str
    size: int
    is_dir: bool
    is_link: bool
    modified: float
    read_only: bool
fs.read(path: str) -> str!
fs.write(path: str, text: str) -> void!
fs.append(path: str, text: str) -> void!
fs.lines(path: str) -> List<str>!
fs.read_bytes(path: str) -> List<byte>!
fs.write_bytes(path: str, data: List<byte>) -> void!
fs.exists(path: str) -> bool
fs.is_file(path: str) -> bool
fs.is_dir(path: str) -> bool
fs.size(path: str) -> int!
fs.info(path: str) -> Info!
fs.list(path: str = ".") -> List<str>!
fs.walk(path: str = ".") -> List<str>!
fs.glob(pattern: str) -> List<str>!
fs.make_dir(path: str) -> void!
fs.remove(path: str) -> void!
fs.remove_all(path: str) -> void!
fs.copy(from: str, to: str) -> void!
fs.move(from: str, to: str) -> void!
fs.current_dir() -> str!
fs.absolute(path: str) -> str!
fs.temp_dir() -> str!
```

### `gzip`

```
gzip.compress(data: List<byte>) -> List<byte>
gzip.decompress(data: List<byte>, limit: int = 1000000000) -> List<byte>!
```

### `hash`

```
hash.sha256(text: str) -> str
hash.sha512(text: str) -> str
hash.sha3(text: str) -> str
hash.blake3(text: str) -> str
hash.md5(text: str) -> str
hash.sha1(text: str) -> str
hash.crc32(text: str) -> int
hash.of(data: List<byte>, kind: str = "sha256") -> str
hash.file(path: str, kind: str = "sha256") -> str!
hash.hmac(key: str, text: str, kind: str = "sha256") -> str
```

### `html`

```
struct html.Element
    id: int
    .select(self, css: str) -> List<Element>
    .first(self, css: str) -> Element?
    .fits(self, css: str) -> bool
    .closest(self, css: str) -> Element?
    .text(self) -> str
    .raw_text(self) -> str
    .attr(self, name: str) -> str?
    .attrs(self) -> Map<str, str>
    .name(self) -> str
    .html(self, inside: bool = false) -> str
    .parent(self) -> Element?
    .next(self) -> Element?
    .previous(self) -> Element?
    .children(self) -> List<Element>
    .links(self, base: str = "") -> List<str>
    .table(self) -> List<List<str>>
html.parse(text: str) -> Element
html.escape(text: str) -> str
html.to_text(text: str) -> str
```

### `http`

```
struct http.Request
    method: str
    path: str
    params: Map<str, str>
    headers: Map<str, str>
    body: str
    data: List<byte>
    .query(self, name: str) -> str?
    .header(self, name: str) -> str?
    .bytes(self) -> List<byte>
    .form(self) -> Map<str, str>
    .files(self) -> Map<str, File>
    .cookies(self) -> Map<str, str>
    .route(self, pattern: str) -> Map<str, str>?
struct http.Response
    body: str = ""
    status: int = 200
    headers: Map<str, str> = [:]
    data: List<byte> = []
    url: str = ""
    .header(self, name: str) -> str?
    .is_ok(self) -> bool
    .check(self) -> Response!
    .bytes(self) -> List<byte>
    .with_cookie(self, name: str, value: str, days: int = 0, secure: bool = false) -> Response
struct http.File
    name: str
    data: List<byte>
    kind: str = ""
struct http.Session
    headers: Map<str, str>
    base: str
    .get(self, url: str, params: Map<str, str> = [:], headers: Map<str, str> = [:], timeout: float = 30.0) -> Response!
    .post(self, url: str, body: str = "", form: Map<str, str> = [:], json: str = "", files: Map<str, File> = [:], headers: Map<str, str> = [:], timeout: float = 30.0) -> Response!
    .send(self, method: str, url: str, body: str = "", headers: Map<str, str> = [:], params: Map<str, str> = [:], form: Map<str, str> = [:], json: str = "", data: List<byte> = [], files: Map<str, File> = [:], timeout: float = 30.0, redirects: int = 10, retries: int = 0) -> Response!
    .cookies(self) -> Map<str, str>
http.session(headers: Map<str, str> = [:], base: str = "", proxy: str = "", trust: str = "", certificate: str = "") -> Session
http.get(url: str, headers: Map<str, str> = [:], params: Map<str, str> = [:], timeout: float = 30.0) -> Response!
http.post(url: str, body: str = "", headers: Map<str, str> = [:], form: Map<str, str> = [:], json: str = "", files: Map<str, File> = [:], timeout: float = 30.0) -> Response!
http.put(url: str, body: str = "", headers: Map<str, str> = [:], json: str = "", timeout: float = 30.0) -> Response!
http.patch(url: str, body: str = "", headers: Map<str, str> = [:], json: str = "", timeout: float = 30.0) -> Response!
http.delete(url: str, headers: Map<str, str> = [:], timeout: float = 30.0) -> Response!
http.send(method: str, url: str, body: str = "", headers: Map<str, str> = [:], params: Map<str, str> = [:], form: Map<str, str> = [:], json: str = "", data: List<byte> = [], files: Map<str, File> = [:], timeout: float = 30.0, redirects: int = 10, retries: int = 0) -> Response!
http.download(url: str, path: str, headers: Map<str, str> = [:], timeout: float = 0.0) -> int!
http.stream(url: str, each: fn(str), method: str = "GET", body: str = "", headers: Map<str, str> = [:], json: str = "", timeout: float = 300.0) -> Response!
http.basic_auth(user: str, password: str) -> Map<str, str>
http.html(body: str, status: int = 200) -> Response
http.json(body: str, status: int = 200) -> Response
http.redirect(url: str) -> Response
http.bytes(data: List<byte>, kind: str = "application/octet-stream") -> Response
http.files(dir: str, path: str) -> Response
http.escape(text: str) -> str
http.serve<R: Reply>(port: int, take handler: fn(Request) -> R, host: str = "127.0.0.1", certificate: str = "") -> void!
```

### `json`

```
json.parse(text: str) -> T!
json.stringify(value: T) -> str
json.pretty(value: T) -> str
json.value(value: T) -> json.Value
json.schema(type: T) -> json.Value
enum json.Value
    .get(self, path: str) -> Value
    .to_text(self) -> str?
    .to_int(self) -> int?
    .to_float(self) -> float?
    .to_bool(self) -> bool?
    .to_list(self) -> List<Value>
    .to_map(self) -> Map<str, Value>
    .is_null(self) -> bool
```

### `jwt`

```
jwt.sign(claims: str, secret: str, seconds: int = 0) -> str!
jwt.verify(token: str, secret: str) -> str!
```

### `log`

```
log.debug(text: str)
log.info(text: str)
log.warn(text: str)
log.error(text: str)
log.level(name: str)
log.file(path: str) -> void!
log.as_json(on: bool = true)
```

### `mail`

```
struct mail.Server
    host: str
    user: str
    password: str
    port: int
struct mail.Mail
    to: str
    subject: str
    text: str = ""
    html: str = ""
    from: str = ""
    cc: str = ""
    bcc: str = ""
    reply_to: str = ""
    files: List<str> = []
mail.server(host: str, user: str = "", password: str = "", port: int = 587) -> Server
mail.send(server: Server, m: Mail) -> void!
```

### `math`

```
const math.pi
const math.e
const math.tau
const math.infinity
math.sqrt(x: float) -> float
math.cbrt(x: float) -> float
math.exp(x: float) -> float
math.log(x: float, base: float? = none) -> float
math.sin(x: float) -> float
math.cos(x: float) -> float
math.tan(x: float) -> float
math.asin(x: float) -> float
math.acos(x: float) -> float
math.atan(x: float) -> float
math.atan2(y: float, x: float) -> float
math.sinh(x: float) -> float
math.cosh(x: float) -> float
math.tanh(x: float) -> float
math.hypot(x: float, y: float) -> float
math.degrees(x: float) -> float
math.radians(x: float) -> float
math.min<T: Num>(a: T, b: T) -> T
math.max<T: Num>(a: T, b: T) -> T
math.is_close(a: float, b: float, tolerance: float = 0.000000001) -> bool
math.gcd(a: int, b: int) -> int
math.lcm(a: int, b: int) -> int
math.factorial(n: int) -> int
math.choose(n: int, k: int) -> int
math.is_prime(n: int) -> bool
```

### `net`

```
struct net.Connection
    .send(self, text: str) -> void!
    .send_bytes(self, data: List<byte>) -> void!
    .read_line(self) -> str?!
    .read(self, most: int = 65536) -> List<byte>!
    .read_exact(self, size: int) -> List<byte>!
    .read_all(self) -> List<byte>!
    .timeout(self, seconds: float)
    .encrypt(self, host: str, trust: str = "") -> void!
    .close(self)
    .address(self) -> str
    .host(self) -> str
struct net.Listener
    .accept(self) -> Connection!
    .port(self) -> int
struct net.Packets
    .send(self, host: str, port: int, data: List<byte>) -> void!
    .receive(self, timeout: float = 0.0) -> Packet!
    .port(self) -> int
struct net.Packet
    data: List<byte>
    host: str
    port: int
net.connect(host: str, port: int, tls: bool = false, timeout: float = 30.0, trust: str = "") -> Connection!
net.listen(port: int, host: str = "127.0.0.1", certificate: str = "") -> Listener!
net.connect_file(path: str) -> Connection!
net.listen_file(path: str) -> Listener!
net.packets(port: int = 0, host: str = "127.0.0.1") -> Packets!
net.lookup(host: str) -> List<str>!
net.is_open(host: str, port: int, timeout: float = 2.0) -> bool
```

### `path`

```
path.join(a: str, b: str, c: str = "", d: str = "") -> str
path.name(path: str) -> str
path.stem(path: str) -> str
path.extension(path: str) -> str
path.parent(path: str) -> str
path.with_extension(path: str, extension: str) -> str
path.parts(path: str) -> List<str>
path.is_absolute(path: str) -> bool
path.normalize(path: str) -> str
path.relative(path: str, from: str) -> str
```

### `process`

```
struct process.Output
    text: str
    errors: str
    code: int
    .is_ok(self) -> bool
process.run(name: str, args: List<str> = [], input: str = "", dir: str = "", timeout: float = 0.0) -> str!
process.output(name: str, args: List<str> = [], input: str = "", dir: str = "", timeout: float = 0.0) -> Output!
process.show(name: str, args: List<str> = [], dir: str = "") -> void!
process.exit(code: int = 0)
```

### `random`

```
random.int(from: int, to: int) -> int
random.float(from: float = 0.0, to: float = 1.0) -> float
random.bool(chance: float = 0.5) -> bool
random.choice<T>(list: List<T>) -> T?
random.sample<T>(list: List<T>, count: int) -> List<T>
random.weighted<T>(list: List<T>, weights: List<float>) -> T?
random.shuffle<T>(mut list: List<T>)
random.normal(mean: float = 0.0, deviation: float = 1.0) -> float
random.seed(n: int)
```

### `re`

```
struct re.Match
    text: str
    start: int
    end: int
    groups: List<str>
    names: Map<str, str>
re.find(pattern: str, text: str) -> Match?
re.find_all(pattern: str, text: str) -> List<Match>
re.matches(pattern: str, text: str) -> bool
re.replace(pattern: str, text: str, with: str) -> str
re.replace_with(pattern: str, text: str, f: fn(Match) -> str) -> str
re.split(pattern: str, text: str) -> List<str>
re.escape(text: str) -> str
re.check(pattern: str) -> void!
```

### `sql`

```
struct sql.Query
    texts: List<str>
    values: List<str>
```

### `sqlite`

```
struct sqlite.Db
    .run(self, sql: str) -> int!
    .query(self, sql: str) -> List<Map<str, json.Value>>!
    .one(self, sql: str) -> Map<str, json.Value>!
    .raw(self, sql: str) -> List<Map<str, json.Value>>!
    .insert<T>(self, table: str, row: T) -> int!
    .begin(self) -> void!
    .commit(self) -> void!
    .rollback(self) -> void!
    .script(self, sql: str) -> void!
    .tables(self) -> List<str>!
sqlite.open(path: str) -> Db!
```

### `stats`

```
stats.mean(list: List<float>) -> float
stats.median(list: List<float>) -> float
stats.percentile(list: List<float>, percent: float) -> float
stats.mode(list: List<float>) -> float
stats.variance(list: List<float>, whole: bool = false) -> float
stats.deviation(list: List<float>, whole: bool = false) -> float
stats.correlation(a: List<float>, b: List<float>) -> float
stats.line(x: List<float>, y: List<float>) -> (float, float)
```

### `time`

```
time.now() -> float
time.sleep(seconds: float)
time.clock() -> float
time.measure(f: fn()) -> float
```

### `toml`

```
toml.parse(text: str) -> T!
toml.stringify(value: T) -> str
```

### `url`

```
struct url.Url
    scheme: str
    host: str
    port: int? = none
    path: str = "/"
    query: Map<str, str> = [:]
    fragment: str = ""
    user: str = ""
    password: str = ""
    .to_text(self) -> str
url.parse(text: str) -> Url!
url.join(base: str, link: str) -> str!
url.encode(text: str) -> str
url.decode(text: str) -> str!
url.query(params: Map<str, str>) -> str
```

### `uuid`

```
uuid.v4() -> str
uuid.v7() -> str
uuid.is_valid(text: str) -> bool
```

### `ws`

```
struct ws.Socket
    .send(self, text: str) -> void!
    .send_bytes(self, data: List<byte>) -> void!
    .receive(self, timeout: float = 0.0) -> str?!
    .receive_bytes(self, timeout: float = 0.0) -> List<byte>?!
    .close(self)
    .path(self) -> str
ws.connect(address: str, headers: Map<str, str> = [:], timeout: float = 30.0, trust: str = "") -> Socket!
ws.serve(port: int, take handler: fn(Socket), host: str = "127.0.0.1", allow: List<str> = [], certificate: str = "") -> void!
```

### `xml`

```
xml.parse(text: str) -> html.Element!
xml.escape(text: str) -> str
```

### `yaml`

```
yaml.parse(text: str) -> T!
yaml.stringify(value: T) -> str
```

### `zip`

```
struct zip.Entry
    name: str
    size: int
    compressed: int
    is_dir: bool
zip.create(path: str, items: List<str>) -> void!
zip.list(path: str) -> List<Entry>!
zip.extract(path: str, to: str) -> int!
zip.read(path: str, name: str) -> List<byte>!
```
