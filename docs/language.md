# The Kolay language

This describes the whole language. To learn it step by step, start with [the guide](guide.md).

## 1. Goals

The order matters. When two goals conflict, the upper one wins.

1. **Safe:** Errors are not hidden. Memory errors and data races cannot happen outside `unsafe`.
2. **Short and simple:** The same work takes the least code that is still easy to read.
3. **Short forms are a choice, not a duty:** Code written step by step is just as correct. A beginner can do everything with variables and loops. Apart from this, no second syntax is added for the same thing.
4. **Fast:** No garbage collector, machine code is produced directly.
5. **Connected:** It calls C libraries.

The language is general purpose: scripts, tools, servers, games and work close to the hardware are written in the same language.

## 2. The language in five minutes

```
let name = "Ada"                 // cannot change
let mut count = 0                // can change
count += 1

fn double(n: int) -> int => n * 2

struct User {
    name: str
    score: float = 0.0

    fn add(mut self, points: float) => self.score += points
}

let mut user = User(name: "Ada")
user.add(5.0)
print("{user.name}: {user.score}")

for i in 0..3 {
    print(double(i))
}
```

## 3. Writing rules

- A line end finishes the statement. There is no `;`.
- A statement continues on the next line if there is an open `(` or `[`, if the line ends with a two-sided operator or a comma, or if the next line starts with `.`.
- Comments start with `//`, documentation comments with `///`. Editors show the latter.
- Text is written in `"..."`, text of several lines in `"""..."""`. `{expression}` puts a value into the text. For the bracket itself, write `\{`.
- Text can also be written inside `{...}`: `"{ages["Ada"]} years old"`. Texts nest at most three levels.
- `text.len()` gives the number of characters, `text.byte_len()` the number of bytes.
- Texts are not joined with `+`, the only way is `{...}`.
- `kolay fmt` only tidies up spaces and indentation. It never turns the long form into the short one or the other way round.

### Long and short forms

Both are correct and give the same result. The compiler has no warnings about the long form, and error messages and documents push nobody to the short one.

```
// step by step
let text = fs.read("notes.txt")?
let mut count = 0
for line in text.lines() {
    if line.contains("TODO") {
        count += 1
    }
}
print(count)

// short
print(fs.read("notes.txt")?.lines().count(line => line.contains("TODO")))
```

## 4. Types

| Type | Meaning |
|---|---|
| `int` | signed 64-bit whole number |
| `float` | 64-bit decimal number |
| `bool` | true or false |
| `byte` | a whole number from 0 to 255; binary data is `List<byte>` |
| `str` | text, UTF-8, cannot be changed in place; in `r"C:\temp\{x}"` nothing has a special meaning |
| `List<T>` | `[1, 2, 3]` |
| `Map<K, V>` | `["a": 1]`, empty: `[:]` |
| `Set<T>` | every value once: `Set([1, 2])`, or `let s: Set<int> = [1, 2]` |
| `Named` | a value of any type that has the trait `Named` |
| `(A, B)` | tuples of two or more values |
| `T?` | a value that may be missing |
| `T!` | a result, or an error with a message |
| `T!E` | a result, or an error of type `E` |
| `fn(A) -> B` | a function |
| `Task<T>`, `Shared<T>`, `Channel<T>` | things that run at the same time |
| `Ptr` | an address that comes from C |

- There is no `null`.
- There are no hidden conversions: `float(n)`, `int(x)`. The one convenience: a constant such as `5` becomes a `float` where a `float` is expected.
- `int(x)` drops the decimals. If the result does not fit, the program stops. Turning text into a number, `"42".to_int()`, can return an error.
- Overflow, division by zero and reaching outside a list stop the program and tell the place, in every build.
- `list[i]` stops when out of bounds, `list.get(i)` gives a `T?`. `list[1..3]`, `list[..3]`, `list[1..]` and `list[1..=3]` give a new list with a part of it and stop if it does not fit, `slice` takes what there is.
- The type is left out in `let` lines and short functions when it can be found. Named functions always state it.
- `byte(n)` stops the program if the number does not fit, `int(b)` always works. Bytes are compared but not calculated with.

### What the built-in types can do

The most used ones are below. `kolay doc str` (or `List`, `Map`, `int`, `float`) shows all of them, and so does [library.md](library.md).

- Text: `len`, `contains`, `starts_with`, `trim`, `strip`, `to_upper`, `to_lower`, `replace`, `slice(0, 5)`, `index_of`, `lines`, `chars`, `words`, `split`, `split_once`, `repeat`, `pad_left`, `title`, `is_blank`, `to_int`, `to_float`, `to_bytes`. For letter rules that depend on the language, name it: `"kivi".to_upper("tr")` gives `KİVİ`.
- List: `len`, `push`, `pop`, `insert`, `remove`, `sort`, `sorted`, `sort_by(u => u.age)`, `reverse`, `get`, `first`, `last`, `take`, `skip`, `slice`, `contains`, `join`, `map`, `filter`, `count`, `sum`, `average`, `any`, `all`, `find`, `fold`, `min`, `max`, `max_by`, `group_by`, `partition`, `unique`, `counts`, `zip`, `chunks`, `parallel_map`.
- Map: `len`, `contains`, `get`, `remove`, `clear`, `keys`, `values`, `merge`, `to_list`, `sorted_by`.
- Set: `len`, `add` and `remove` (both tell whether something changed), `contains`, `union`, `common`, `minus`, `is_part_of`, `to_list`, `map`, `filter`, `count`, `any`, `all`. `list.to_set()` makes one.
- Number: `abs`, `clamp`, `pow`, `group`, `to_base`, `bit_and`, `shift_left`; `round(2)`, `floor`, `ceil`, `format(2)`.
- Everywhere: `print`, `input("Name: ")`, `int`, `float`, `byte`, `stop`, `assert`, and `clone` on values.

## 5. Functions

```
fn area(width: float, height: float = 1.0) -> float => width * height

fn greet(name: str) {
    print("Hello {name}")
}

print(area(3.0))
print(area(3.0, height: 2.0))
greet("Ada")
```

- The body is written with `{ }` and `return`. If it is a single expression, `=>` makes it shorter. Without a return type, the function returns nothing.
- Short functions: `x => x * 2`, `(a, b) => a + b`, `() => 5`.
- A function is a value. It can be kept in a variable, a list or a field, and can be a parameter or a result:

```
fn adder(n: int) -> fn(int) -> int => x => x + n

let add5 = adder(5)
print(add5(1))
print([1, 2, 3].map(add5))
```

- If the parameter type of a short function is not clear from around it, write it on the name: `let double: fn(int) -> int = x => x * 2`
- Two functions cannot have the same name.
- Type parameters are not written in calls, they are found from the expected type: `let config: Config = json.parse(text)?`

## 6. Errors and missing values

```
struct Config { host: str, port: int = 80 }

fn load(path: str) -> Config! {
    let text = fs.read(path)?
    if text.is_empty() {
        fail "the file is empty: {path}"
    }
    return json.parse(text)?
}

match load("config.json") {
    ok(config) => print(config.host)
    err(error) => print("could not be read: {error}")
}
```

- In a function that returns `T!`, `return value` is success and `fail` is an error. Success needs no wrapping.
- `?`, `fail` and `return` in the braces of a short function belong to that function. If it is given to `map`, `filter` and the like, `?` and `fail` leave the function around it: `let numbers = lines.map(l => l.to_int()?)`
- `?` passes an error or a missing value on to the caller: the error inside `T!`, `none` inside `T?`. If the two are mixed the compiler stops, and `x or fail "..."` is written.
- `x or y` uses `y` if there is no value or an error. On the right there can also be `return`, `fail`, `break` or `continue`, or a block in braces with several lines. The last line of the block is the value, unless the block leaves with one of these.
- `or` is only for this. The logical operators are `&&`, `||` and `!`.
- Code that leaves a possible error unused does not compile.
- When `?` meets an error in the main file, the message and the line are printed and the program ends with code 1.
- `if let user = find_user(1) { ... }` is only for `T?`. It cannot be used with something that can fail, because it would hide the error. `if let mut` changes the value where it is.
- Conditions can be joined: `if let user = find_user(1) && user.age > 18 && let mail = user.email { ... }`. Names are known from their place on. The same works with `while`.
- In a `match` on `T?`, the patterns are `some(x)` and `none`.

If the caller needs to tell errors apart, write an error type. It is usually an enum:

```
enum ReadError {
    missing(path: str)
    bad(line: int)
}

fn load(path: str) -> int!ReadError {
    if path.is_empty() { fail ReadError.missing(path) }
    return 1
}

match load("") {
    ok(n) => print(n)
    err(ReadError.missing(p)) => print("no such file: {p}")
    err(ReadError.bad(line)) => print("line {line} is broken")
}
```

`?` passes on the same error type as it is. In a function with a plain `T!`, any error is turned into text. Converting between two error types is done by hand, with `match`.

## 7. Memory

A value is given to a function in one of three ways:

| Definition | Call | Meaning |
|---|---|---|
| `items: List<int>` | `f(items)` | Reads. The value stays yours. |
| `mut items: List<int>` | `f(mut items)` | Changes it in place. |
| `take items: List<int>` | `f(items)` | Takes it over. Using it afterwards does not compile. |

For methods these are `self`, `mut self` and `take self`, and calls need no mark.

**Copied values:** Numbers, `bool`, `str`, and structs, enums and tuples made only of these are copied when assigned. The contents of a `str` are shared with a counter and not copied.

**Moved values:** `List`, `Map`, `Set`, values held as a trait, types that contain themselves, and the types that contain them. After `let b = a`, `a` can no longer be used. If you need a copy, write `a.clone()`.

The rules the compiler checks:

1. While a value is being changed, it cannot be read or changed from anywhere else. For example, a list cannot be changed inside the `for` that goes over it. If a call both reads and changes the same variable, a copyable value is read first. For a value that cannot be copied, the compiler stops.
2. The names that come from `for`, `match` and `if let` borrow the value until the block ends. To change it, write `for mut item in items`. If the value looked at is your own variable, a name from `match` or `if let` can be given to another owner, and then the variable itself can no longer be used. If the value can be copied it is read first, so the body can change the variable: `match state { State.start => { state = State.run } _ => {} }`
3. `first`, `last`, `find` and `get` give a copy if the item can be copied. Otherwise the item stays where it is and can only be looked at: with `if let`, `while let` or `match`, by going on after it (`users.find(u => u.id == 7)?.name`), after an `or` that leaves (`(users.first() or return).name`), in a text, or compared with `none`. While you look at it, its list or map cannot change. To keep the item, copy it: `users.first().clone()`.
4. A borrowed value cannot be stored in a struct or returned from a function. This is why there are no lifetime marks.
5. A value is cleaned up when the block of its owner ends.

**Short functions:** A short function given to a parameter whose type is written directly as `f: fn(...)` lives only during the call. It borrows the variables outside and can change them. Such a parameter cannot be stored, for that write `take f: fn(...)`. A short function that is stored or runs on another thread copies or moves what it uses, and cannot change the variables outside.

**Shared ownership:** If several places need to change the same value, use `Shared<T>`:

```
let total = Shared(0)
total.with(mut n => n += 1)
print(total.get())
```

**The price:** Structures such as graphs need indexes or `Shared<T>`. `Shared` values that point to each other stay in memory until the program ends. Entering the same value twice with nested `with` stops the program. If two tasks lock two values in opposite order, both wait forever, and the compiler does not catch this.

## 8. Defining data

```
enum Shape {
    circle(radius: float)
    rect(width: float, height: float)

    fn area(self) -> float => match self {
        Shape.circle(r) => math.pi * r * r
        Shape.rect(w, h) => w * h
    }
}

print(Shape.rect(width: 3.0, height: 4.0).area())
```

- Making a struct looks like a function call: `User(name: "Ada")`. Field names are always written.
- The values of an enum case are given in order or by name. A case is always written with the name of its type.
- A type can contain itself: `struct Node { value: int, next: Node? = none }`. The inner value is kept elsewhere in memory, nothing has to be written for it. A type that could never end, such as `struct A { a: A }`, does not compile.
- Methods are inside the type, there is no separate `impl` block. There is no inheritance.
- `match` must cover every case. A missing case and a branch that can never be reached are compile errors. Patterns: constant, `a | b`, `_`, name, enum case, tuple. Extra condition: `n if n > 5 => ...`. If the values of a case are not needed, the parentheses can be left out: `Shape.circle => ...`
- `if` and `match` can also give a value: `let label = if n > 5 { "many" } else { "few" }`. In a branch with several lines, the last one is the value. The same is true for a short function in braces. Only functions with a name need `return`.

Shared behaviour is defined with a `trait`:

```
trait Named {
    fn title(self) -> str
}

struct Book: Named {
    name: str

    fn title(self) -> str => self.name
}

fn show<T: Named>(item: T) => print(item.title())

show(Book(name: "Dune"))
```

A trait method with a body comes ready-made, and a type can write its own instead. `Self` is the name of the type that adds the trait.

A trait can also be used as a type. Values of different types can then be kept together:

```
let shelf: List<Named> = [Book(name: "Dune"), Film(name: "Alien")]
for item in shelf { print(item.title()) }

fn label(item: Named) -> str => "* {item.title()}"
print(label(Book(name: "Dune")))
```

- Only the methods of the trait can be called on such a value. It is moved, not copied, and it can be printed, cloned and compared.
- As a parameter, `item: Named` is a short form of `fn label<T: Named>(item: T)`. It takes every type with this trait and has no extra cost. Elsewhere the right method is chosen while the program runs, which costs a little more than a direct call.
- This works for traits whose methods have `self`, do not use `Self` and have no type parameters.

Functions, structs and enums can take type parameters:

```
struct Box<T> {
    value: T
    fn swap<U>(self, take other: U) -> Box<U> => Box(value: other)
}

print(Box(value: 5).swap("five"))
```

- Type parameters are found from the use: `Box(value: 5)` is a `Box<int>`. If they cannot be found, write the type on the name.
- A `T` without a bound can be stored, moved, compared with `==`, cloned and printed. More needs a bound: `Num` for numbers, `Ord` for things that can be ordered, `Key` for the keys of a Map and the values of a Set (these can be copied), or a trait. Several are joined with `+`.
- Generic code is checked where it is written, even if it is never used. People who use a library do not see errors from inside it.
- It is compiled separately for each type and has no extra cost at run time.

Tuples keep a few values together without naming them:

```
let point = (3, "left")
print(point.0)
let (x, side) = point
for (name, age) in [("Ada", 36), ("Bob", 41)] { print("{name} {age}") }
```

## 9. Loops

`for x in list`, `for i in 0..10` (without 10), `for i in 0..=10` (with 10), `while condition`, `while let`, `break`, `continue`.

`(0..10).step(3)` gives 0, 3, 6, 9 and `(0..10).reversed()` counts down from 9. `(0..5).to_list()` makes a list of them.

With two names, the first is the index in a list and the key in a `Map`:

```
let names = ["Ada", "Bob"]
let ages = ["Ada": 36, "Bob": 41]
for i, name in names { print("{i}: {name}") }
for name, age in ages { print("{name} is {age}") }
```

Operations such as `map`, `filter`, `count`, `sum` and `join` can be chained. A chain passes the elements through one by one and builds no lists in between.

### Map

```
let mut ages = ["Ada": 36]
ages["Bob"] = 41                  // adds it, or changes it if it is there
ages["Ada"] += 1                  // the program stops if it is missing
print(ages.get("Cleo") or 0)      // a value to use if it is missing
```

- Keys, and the values of a `Set`, are `int`, `str`, `bool`, `byte`, and tuples, `T?`, structs and enums made of these. A `float` cannot be a key, because it is not always equal to itself. Entries keep the order in which they were added. The order does not matter when two maps are compared.
- `remove` gives the removed value as `V?`. It keeps the order, and its speed does not depend on the size of the map.
- A value that is not copied, such as a list, stays in the map and `get` lets you look at it: `if let scores = m.get(key) { ... }`. See Memory for the rule.
- With a single name, the entry comes as a tuple `(key, value)`.
- Short functions get the key and the value separately: `ages.filter((name, age) => age > 40).count()`

### json

```
struct User { name: str, age: int = 18, email: str? = none }

let user: User = json.parse("""\{"name": "Ada"}""")?
print(json.stringify(user))
print(json.pretty(user))
```

- The target type is written and fields are matched by name. A missing field takes its default, and it is an error if there is none. Extra fields are skipped.
- The error message tells the place: `json: tags[0]: expected str, found a number`
- `json.schema(User)` describes the form of a type as a json schema, with the `///` lines of its fields.
- An enum case is `"stop"` without values and `{"move": {"x": 1, "y": 2}}` with values. Infinite and undefined `float` values are written as `null`.

## 10. Running at the same time

```
fn slow_sum(n: int) -> int => (0..n).sum()

let task = spawn slow_sum(1_000_000)
print("working")
print(task.wait())
```

- `spawn f(x)` or `spawn { ... }` gives a `Task<T>`. A task with a name is waited for when the block of its owner ends, one without a name when the function ends. No work is forgotten in the background.
- Values given to a task are copied or moved, so there are no data races.
- If the task can fail, `wait()` gives a `T!` too. If nobody waits for such a task, the code does not compile and the error is not hidden.
- If a task crashes, the whole program stops.
- There is no `async` or `await`. Tasks are threads of the operating system.

For the common case there is `parallel_map`. It spreads the work over the cores and keeps the order of the results:

```
let sizes = ["a.txt", "b.txt"].parallel_map(path => path.len())
print(sizes)
```

`Shared` is for several tasks changing the same value, `Channel` is for talking to each other:

```
let total = Shared(0)
spawn total.with(mut n => n += 1)

let jobs: Channel<str> = Channel()
spawn { for job in jobs { print(job) } }
jobs.send("first job")
jobs.close()
```

Programs that use none of these pay nothing for them, their counters are not atomic.

### http

```
print(http.get("https://example.com")?.body)
http.serve(8080, req => "Hello {req.query("name") or "guest"}")?
```

- `http.get`, `post`, `put`, `patch` and `delete` make requests. They take `params:`, `json:`, `form:`, `files:`, `headers:` and `timeout:`. `http.download` saves a file, `http.session` keeps cookies and headers between requests.
- `http.html`, `http.json`, `http.bytes`, `http.files` and `http.redirect` make responses. `http.escape` makes text from users safe to show in html.
- `http.serve` handles requests at the same time. The function returns text or an `http.Response`, and both can fail with `!`.
- A request that fails or crashes gets a 500 response, and the detail is only written on the server's screen. Other requests go on.
- The server can be reached only from your own computer unless `host` is given.
- With `certificate:` the server speaks https. The text holds the certificate and its private key in the PEM format. `ws.serve` and `net.listen` take the same.
- Responses such as 404 are not errors, look at `page.status` and `page.is_ok()`.

### process

```
let branch = process.run("git", ["branch", "--show-current"])?   // its output comes as text
process.show("npm", ["install"])?                                // runs on the screen

let r = process.output("git", ["status"])?                       // when details are needed
print("{r.code} {r.text} {r.errors}")
```

- `run` and `show` fail if the program ends with a failure code, and the message of `run` includes the error output of the program. `output` does not count the code as an error, look at `r.code` and `r.is_ok()`.
- Values are given as a list and do not go through a shell. A `;` or `&` in text from a user cannot start a new command. For the same reason `|`, `>` and `*` do not work. For shell commands on Windows, write `process.run("cmd", ["/c", "dir"])`.
- `input:` gives text to the program, `dir:` is the folder to run in, `timeout:` is the longest wait in seconds. When time runs out, the program and everything it started are stopped.
- `process.exit(2)` ends your own program with this code.

### Databases

```
struct User { id: int, name: str, age: int }

let db = sqlite.open("app.db")?
db.run("create table if not exists users (id integer primary key, name text, age int)")?
db.insert("users", ["name": "Ada"])?

let limit = 18
let adults: List<User> = db.query("select * from users where age >= {limit}")?
let count: int = db.one("select count(*) from users")?
```

- The values in `{}` are sent beside the query and never become a part of it, so nobody can change the query through a value. For this reason the query has to be written in the call itself, a text made elsewhere is an error (E0217). For the rare cases where that is needed there is `db.raw`.
- Do not put quotes around `{}`. For a part of a text write `like {"%{word}%"}`.
- `query` gives a list, `one` the first row. The type decides how rows are read: a struct by the names of the columns, a tuple by their order, any other type from a single column. `one` with a `T?` gives `none` if there is no row.

Packages for other databases work the same way. A function that has a parameter of the type `sql.Query` receives the text and the values apart:

```
fn show(q: sql.Query) {
    print(q.texts)
    print(q.values)
}

let name = "Ada"
show("select * from users where name = {name}")   // ["select * from users where name = ", ""] and ["\"Ada\""]
```

The values are json texts, bytes are written as `x4869`. The rules are the same as for `sqlite`: only a text that is written at this place becomes a query, and `sql.Query(texts: [text], values: [])` is the way for the rare other cases.

### Command line programs

```
/// Resizes pictures
struct Args {
    /// The picture to read
    file: str
    /// Width in pixels
    width: int = 800
    /// Print every step
    verbose: bool = false
}

let args: Args = cli.parse()
```

The struct describes the program: fields without a default are given by place, the others as `--width 400` or `-w 400`, and `--help` is written from the `///` lines. An enum makes subcommands.

### The rest of the standard library

No library needs an `import`. `kolay doc` lists them and `kolay doc html` explains one, the same text is in [library.md](library.md).

| Area | Libraries |
|---|---|
| This computer | `fs`, `path`, `env`, `process`, `cli`, `console`, `log`, `time`, `date` |
| Internet | `http`, `url`, `html`, `browser`, `ws`, `net`, `mail` |
| Data | `json`, `csv`, `toml`, `yaml`, `xml`, `sqlite`, `sql`, `zip`, `gzip`, `base64`, `bytes`, `re` |
| Security | `crypto`, `hash`, `jwt`, `uuid` |
| Numbers | `math`, `random`, `stats` |

`csv.parse`, `toml.parse` and `yaml.parse` fill your own types like `json.parse`. When the form of the data is not known, read it into a `json.Value` and ask it: `v.get("users.0.name").to_text()`.

## 11. Files and packages

- The main file runs from top to bottom, there is no `main`. Other files hold only definitions.
- Variables of the main file are not visible inside functions, they are passed as parameters. Constants visible everywhere are written as `const LIMIT = 10`.
- Every file is a module: `import utils`, then `utils.f()`. What can be used from outside is marked with `pub`. The fields and methods of a `pub` type are visible too.
- A file in a subfolder is imported with `import shapes.circle` and used as `circle.f()`. The path starts from the folder of the main file. Files can import each other.

### Packages

A package is a folder with a `lib.kly` file at its root. Its code is in a GitHub repository, where every version is a tag such as `v1.0.0`. Approved packages have a short name in the list of kolaylang.com. A repository that is not in the list can be used too, with its owner and name.

```sh
kolay new trial           # a folder with kolay.toml and main.kly
kolay add kanat           # adds the newest approved version
kolay add alice/color     # any repository, with a warning that nobody has checked it
kolay run                 # runs main.kly when no file is named
```

- `import color` takes the `lib.kly` file of the package, `import color.tones` the file `tones.kly` in it. Only what is `pub` is visible. For a repository the name is the repository name without a leading `kolay-`, and `--name` changes it.
- `kolay add alice/color@v1.2.0` adds an exact version, `kolay add ../color` a folder on your computer. For a repository without tags, its latest commit is used.
- `kolay.toml` holds the lowest wanted versions. If several want the same package with different versions, the newest of those is used, and a newer version that nobody asked for does not come on its own. Versions with different major numbers (`v1` and `v2`) can live side by side.
- A short name is looked up in the list of kolaylang.com. If it is not there, or not approved yet, it is not found. The site gives the repository, the approved commit and the hash of its content, the code itself comes from GitHub. So a tag that is moved later changes nothing for others.
- An approved version can be blocked later, if it turns out to be harmful. It is not downloaded any more, and `kolay add`, `update` and `install` warn the projects that already have it.
- `kolay.lock` remembers where a package came from, and the project stays with it.
- `kolay update` moves to the newest compatible version and only announces a new major version. `kolay remove name` removes a package.
- `kolay.lock` holds the exact commits and content hashes. If the downloaded content does not match, the package is not used. `kolay run` downloads missing packages itself, after that no internet is needed.
- Adding a package only downloads files, none of its code runs meanwhile.
- All projects of a person share one folder for downloads, and every version is there once: `%LOCALAPPDATA%\kolay\packages` on Windows, `~/.cache/kolay/packages` elsewhere, or the folder in `KOLAY_PACKAGES`. It stays when Kolay is updated or removed, and can be deleted at any time: what is needed is downloaded again.
- `kolay list` shows the packages of a project, what they may do and where they are. `kolay install` checks the files of all packages and downloads damaged ones again.

### Package permissions

A downloaded package can only compute on its own. For these it needs permission from the owner of the project:

| Permission | What it allows |
|---|---|
| `files` | reading and writing files (`fs`, `sqlite`, `zip`, and what saves or reads files in other libraries) |
| `net` | connecting to the internet and the network (`http`, `ws`, `net`, `mail`) |
| `process` | running other programs, which can do anything (`process`, `browser`) |
| `env` | reading the values given to the program and the settings of the system (`env`, `cli`) |
| `c` | C code and `unsafe`, which cannot be checked and can do anything |

- `kolay add` and `kolay update` show the new permissions wanted by the package and the packages it uses, and ask. If the answer is no, nothing changes. Where no question can be asked, write `--allow files,net`.
- Permissions are kept in the `[allow]` section of `kolay.toml`: `"alice/color" = ["net"]`. Only the project's own file counts, a package cannot give itself permissions. `kolay allow alice/color net` gives one by hand.
- A program with a package that goes beyond its permissions does not compile (E0215). A package without permission cannot use another package that has it as a middleman either.
- Permissions are checked while compiling and do not slow the program down. This is enough because the language has no other way to reach these things.
- The project's own files and packages from local folders are not limited. A project you got from someone else counts as your own code.
- Permissions limit what a package can reach, not whether it is correct. A package sees the data you give it, `net` covers every address and `files` every file the program can open.

## 12. Other languages

```
extern "C" link "m" {
    fn cos(x: float) -> float
}

fn cosine(x: float) -> float => unsafe { cos(x) }

print(cosine(0.0))
```

- Besides `int`, `float`, `bool`, `str` and `Ptr`, the small types of C (such as `i32` and `f32`) are used only in these declarations. A `mut` parameter takes back the value C writes.
- If a text from C may be missing, write `str?`.
- The library is searched for in the folder of the program and then in the system. If it is not found, there is a clear message before the program starts.
- The compiler cannot check that a declaration is correct, so calls are inside `unsafe`.

## 13. Tools

- `kolay check --json` gives each error with its place and a ready fix:

```json
{
  "code": "E0201",
  "file": "main.kly", "line": 2, "column": 1,
  "message": "'x' cannot be changed",
  "fix": {"line": 1, "replace": "let x", "with": "let mut x"}
}
```

- There are no macros and no custom operators. What runs can be seen by looking at the code.
- `kolay lsp` talks to editors over the common protocol (LSP). Errors, types, completion and formatting come from the compiler itself, so the editor and `kolay run` never disagree.
- `kolay build file.kly` makes a program file that works on its own. The people you give it to do not need `kolay`.
- Tests are next to the code and run with `kolay test`:

```
fn double(n: int) -> int => n * 2

test "doubles" {
    assert(double(4) == 8)
}
```

When a program stops, it shows the way to the place, the innermost function first:

```text
program stopped: division by zero
  --> main.kly:4 in average
      called from main.kly:10 in report
      called from main.kly:19
```

## 14. How the compiler works

```text
source -> lexer -> parser -> type check -> MIR -> move check -> Cranelift -> kolay run, kolay build
```

- The meaning of the language is settled in one place, while producing MIR. The back end reads only MIR.
- `kolay run` and `kolay build` produce the same code, so they behave the same. The tests check both.
- Something that is not supported always gives a clear error and is never skipped silently.
- The parser does not stop at the first error, it reports several together.
- New things are added to the library first. New syntax is considered only when the library is not enough.

## 15. Grammar

```ebnf
File       = { Import | Item | Stmt } ;
Import     = "import" Name { "." Name } ;
Item       = [ "pub" ] ( Fn | Struct | Enum | Trait | Const ) | Extern | Test ;
Fn         = "fn" Name [ Generics ] "(" [ Params ] ")" [ "->" Type ]
             ( Block | "=>" ( Expr | Assign ) ) ;
Params     = Param { "," Param } ;
Param      = [ "mut" | "take" ] ( "self" | Name ":" Type [ "=" Expr ] ) ;
Generics   = "<" Name [ ":" Bounds ] { "," Name [ ":" Bounds ] } ">" ;
Bounds     = Name { "+" Name } ;
Struct     = "struct" Name [ Generics ] [ ":" Bounds ] "{" { Field | Fn } "}" ;
Field      = Name ":" Type [ "=" Expr ] ;
Enum       = "enum" Name [ Generics ] [ ":" Bounds ] "{" { Case | Fn } "}" ;
Case       = Name [ "(" Params ")" ] ;
Trait      = "trait" Name "{" { FnSig [ Block | "=>" Expr ] } "}" ;
FnSig      = "fn" Name [ Generics ] "(" [ Params ] ")" [ "->" Type ] ;
Const      = "const" Name [ ":" Type ] "=" Expr ;
Extern     = "extern" String [ "link" String ] "{" { FnSig } "}" ;
Test       = "test" String Block ;

Type       = BaseType [ "?" | "!" [ BaseType ] ] ;
BaseType   = Name { "." Name } [ "<" Type { "," Type } ">" ]
           | "(" Type "," Type { "," Type } ")"
           | "fn" "(" [ Type { "," Type } ] ")" [ "->" Type ] ;

Block      = "{" { Stmt } "}" ;
Stmt       = Let | Assign | If | While | For | "unsafe" Block | Jump | Expr ;
Let        = "let" ( [ "mut" ] Name [ ":" Type ] | Names ) "=" Expr ;
Names      = "(" [ "mut" ] Name "," [ "mut" ] Name { "," [ "mut" ] Name } ")" ;
Assign     = Postfix ( "=" | "+=" | "-=" | "*=" | "/=" ) Expr ;
Cond       = CondPart { "&&" CondPart } ;
CondPart   = Expr | "let" [ "mut" ] Name "=" Expr ;
Range      = [ Expr ] ( ".." | "..=" ) [ Expr ] ;
If         = "if" Cond Block [ "else" ( If | Block ) ] ;
While      = "while" Cond Block ;
For        = "for" ( [ Name "," ] [ "mut" ] Name | Names ) "in" Expr Block ;
Jump       = "return" [ Expr ] | "fail" Expr | "break" | "continue" ;

Expr       = Lambda | OrElse ;
Lambda     = ( LParam | "(" [ LParam { "," LParam } ] ")" ) "=>" ( Block | Expr | Assign ) ;
LParam     = [ "mut" ] Name ;
OrElse     = Logic [ "or" ( OrElse | Jump ) ] ;
Logic      = (* binary operators, by the precedence below *) ;
Unary      = ( "-" | "!" | "spawn" ) Unary | Postfix ;
Postfix    = Primary { "." ( Name | Int ) | "(" [ Args ] ")" | "[" ( Expr | Range ) "]" | "?" } ;
Args       = Arg { "," Arg } ;
Arg        = [ Name ":" ] [ "mut" ] Expr ;
Primary    = Literal | Name | "(" Expr { "," Expr } ")" | ListLit | MapLit
           | Match | IfExpr | "unsafe" "{" Expr "}" ;
ListLit    = "[" [ Expr { "," Expr } ] "]" ;
MapLit     = "[" ( ":" | Expr ":" Expr { "," Expr ":" Expr } ) "]" ;
IfExpr     = "if" Cond Block "else" ( IfExpr | Block ) ;   (* the last line is the value *)
Match      = "match" Expr "{" { Pattern [ "if" Expr ] "=>" ( Block | Expr | Jump ) } "}" ;
Pattern    = SubPat { "|" SubPat } ;
SubPat     = "_" | Literal | Name { "." Name } [ "(" Pattern { "," Pattern } ")" ]
           | "(" Pattern "," Pattern { "," Pattern } ")" ;
```

Precedence, from weak to strong: `or`, `||`, `&&`, comparison (cannot be chained), `..` and `..=`, `+ -`, `* / %`, unary operators, postfix (`.` `()` `[]` `?`).

Fields, enum cases and `match` branches are separated by a line end or a comma.
