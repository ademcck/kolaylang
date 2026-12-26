# Learn Kolay

This guide starts at the first line and ends with programs that read web pages, keep a database and run on all cores. You do not need to know another language.

Every example can be saved as `main.kly` and started with `kolay run main.kly`. What a line prints is written next to it after `->`.

| Basics | Your own data | Real programs |
|---|---|---|
| [1. First program](#1-first-program) | [7. Structs](#7-structs) | [13. Files, json and csv](#13-files-json-and-csv) |
| [2. Values and variables](#2-values-and-variables) | [8. Enums and match](#8-enums-and-match) | [14. The internet](#14-the-internet) |
| [3. Text](#3-text) | [9. Missing values](#9-missing-values) | [15. A database](#15-a-database) |
| [4. Decisions and loops](#4-decisions-and-loops) | [10. Errors](#10-errors) | [16. Command line programs](#16-command-line-programs) |
| [5. Functions](#5-functions) | [11. Who owns a value](#11-who-owns-a-value) | [17. Many things at the same time](#17-many-things-at-the-same-time) |
| [6. Lists and maps](#6-lists-and-maps) | [12. Traits and type parameters](#12-traits-and-type-parameters) | [18. Passwords and secrets](#18-passwords-and-secrets) |
| | | [19. Several files and packages](#19-several-files-and-packages) |
| | | [20. Tests, tools and sharing](#20-tests-tools-and-sharing) |

At the end there is [a table for those who come from another language](#coming-from-another-language) and [a list of common mistakes](#common-mistakes). The exact rules are in the [language reference](language.md), all libraries in the [library list](library.md).

---

# Basics

## 1. First program

```rust
print("Hello!")            // -> Hello!
```

A program runs from top to bottom. There is no `main` function and nothing to import. Text after `//` is a note for people.

```sh
kolay run main.kly         # compiles and runs
kolay check main.kly       # only looks for mistakes
kolay new hello            # makes a folder for a new project
```

## 2. Values and variables

```rust
let name = "Ada"           // cannot change
let mut age = 36           // can change
age += 1
print("{name} is {age}")   // -> Ada is 37
```

Values do not change unless you write `mut`. The kind of a value is found on its own, but you can write it: `let age: int = 36`.

| Type | Examples |
|---|---|
| `int` | `42`, `1_000_000`, `-7` |
| `float` | `3.14`, `2.0` |
| `bool` | `true`, `false` |
| `str` | `"text"` |
| `List<int>` | `[1, 2, 3]` |
| `Map<str, int>` | `["Ada": 36, "Bob": 41]` |
| `Set<int>` | `Set([1, 2, 3])`, every value only once |

Whole numbers and decimals are not mixed by accident, you say which one you want:

```rust
let people = 3
let cake = 10.0
print(cake / float(people))              // -> 3.3333333333333335
print((cake / float(people)).round(2))   // -> 3.33
print(7 / 2)                             // -> 3
print(7 % 2)                             // -> 1
```

## 3. Text

`{}` puts any value into a text.

```rust
let word = "banana"
print("{word} has {word.len()} letters")   // -> banana has 6 letters
print(word.to_upper())                     // -> BANANA
print(word.replace("a", "o"))              // -> bonono
print(word.slice(0, 3))                    // -> ban
print(word.contains("nan"))                // -> true
print("a, b, c".split(", "))               // -> ["a", "b", "c"]
print("  tidy  ".trim())                   // -> tidy
```

Several lines go between `"""`. In `r"..."` nothing has a special meaning, which is handy for Windows paths and search patterns.

```rust
let letter = """
Dear reader,
this has two lines.
"""
print(letter.lines().len())                    // -> 2
print(re.find(r"\d+", "room 42")?.text)        // -> 42
```

## 4. Decisions and loops

```rust
let score = 72
if score >= 85 {
    print("great")
} else if score >= 50 {
    print("passed")                        // -> passed
} else {
    print("failed")
}

let label = if score >= 50 { "passed" } else { "failed" }
print(label)                               // -> passed
```

If a branch has several lines, the last one is its value:

```rust
let total = 120.0
let price = if total > 100.0 {
    let discount = total * 0.1
    total - discount
} else {
    total
}
print(price)                               // -> 108.0
```

Conditions are joined with `&&` (and), `||` (or) and turned around with `!` (not).

```rust
for i in 0..3 { print(i) }                 // 3 is not included
// -> 0
// -> 1
// -> 2

for name in ["Ada", "Bob"] { print(name) }
// -> Ada
// -> Bob

let mut n = 10
while n > 3 { n -= 4 }
print(n)                                   // -> 2
```

`0..=3` includes the 3, `(0..10).step(5)` takes bigger steps and `(0..3).reversed()` counts down. `break` leaves a loop and `continue` goes on with the next round.

## 5. Functions

```rust
fn area(width: float, height: float = 1.0) -> float {
    return width * height
}

print(area(3.0))                           // -> 3.0
print(area(3.0, height: 2.0))              // -> 6.0
```

If the body is one expression, there is a shorter form. Both are fine:

```rust
fn double(n: int) -> int => n * 2
print(double(21))                          // -> 42
```

A function without a name is written with `=>` and can be given to other functions:

```rust
let numbers = [1, 2, 3, 4]
print(numbers.map(n => n * n))             // -> [1, 4, 9, 16]
print(numbers.filter(n => n % 2 == 0))     // -> [2, 4]
```

## 6. Lists and maps

```rust
let mut fruits = ["pear", "apple"]
fruits.push("fig")
fruits.sort()
print(fruits)                              // -> ["apple", "fig", "pear"]
print(fruits[0])                           // -> apple
print(fruits.len())                        // -> 3
print(fruits.join(" + "))                  // -> apple + fig + pear
print([3, 9, 4].max() or 0)                // -> 9
```

A range takes a part of a list. The second number is not included, and what is left out means up to the end:

```rust
let days = ["Mon", "Tue", "Wed", "Thu", "Fri"]
print(days[1..3])                          // -> ["Tue", "Wed"]
print(days[..2])                           // -> ["Mon", "Tue"]
print(days[3..])                           // -> ["Thu", "Fri"]
```

A map finds a value by its key:

```rust
let mut ages = ["Ada": 36]
ages["Bob"] = 41
ages["Ada"] += 1
print(ages.get("Ada") or 0)                // -> 37
print(ages.get("Cleo") or 0)               // -> 0
for name, age in ages { print("{name}: {age}") }
// -> Ada: 37
// -> Bob: 41
```

A set keeps every value once and finds it at once, no matter how many there are:

```rust
let mut seen = Set(["red", "blue"])
print(seen.add("red"))                     // -> false
print(seen.add("green"))                   // -> true
print(seen.contains("blue"))               // -> true
print(seen.common(Set(["blue", "pink"])))  // -> Set(["blue"])
```

The same work step by step and in one line. Choose the one you can read:

```rust
let words = ["red", "blue", "red", "green"]

let mut count = 0
for w in words {
    if w == "red" { count += 1 }
}
print(count)                               // -> 2

print(words.count(w => w == "red"))        // -> 2
```

---

# Your own data

## 7. Structs

A struct keeps values that belong together, and the functions that work on them.

```rust
struct Account {
    owner: str
    balance: float = 0.0

    fn deposit(mut self, amount: float) {
        self.balance += amount
    }
    fn describe(self) -> str => "{self.owner} has {self.balance}"
}

let mut account = Account(owner: "Ada")
account.deposit(50.0)
print(account.describe())                  // -> Ada has 50.0
```

`self` reads the value, `mut self` may change it. There is no inheritance.

A struct can hold more of its own kind, for things such as folders, comments and family trees:

```rust
struct Folder {
    name: str
    size: int = 0
    inside: List<Folder> = []

    fn total(self) -> int => self.size + self.inside.map(f => f.total()).sum()
}

let home = Folder(name: "home", size: 5, inside: [Folder(name: "music", size: 20), Folder(name: "mail", size: 7)])
print(home.total())                        // -> 32
```

## 8. Enums and match

An enum is one of several cases, and each case can carry its own values. `match` looks at the case. If you forget one, the program does not compile.

```rust
enum Payment {
    cash
    card(number: str)
    transfer(bank: str, days: int)
}

fn describe(p: Payment) -> str => match p {
    Payment.cash => "in cash"
    Payment.card(number) => "with the card ending in {number.slice(-4)}"
    Payment.transfer(bank, days) if days > 3 => "slowly over {bank}"
    Payment.transfer(bank, _) => "over {bank}"
}

print(describe(Payment.cash))                   // -> in cash
print(describe(Payment.card("5500 1234")))      // -> with the card ending in 1234
print(describe(Payment.transfer("ABC", 5)))     // -> slowly over ABC
```

`match` works on numbers and text too:

```rust
let day = 6
let kind = match day {
    6 | 7 => "weekend"
    _ => "work day"
}
print(kind)                                     // -> weekend
```

## 9. Missing values

There is no `null`. A value that may be missing has a `?` in its type, and you cannot use it before you have looked.

```rust
struct User { name: str, email: str? = none }

let user = User(name: "Ada")
print(user.email or "no address")               // -> no address

if let email = user.email {
    print("writing to {email}")
} else {
    print("cannot write")                       // -> cannot write
}
```

More conditions can follow with `&&`: `if let email = user.email && email.contains("@") { ... }`

## 10. Errors

A function that can fail has a `!` in its result. `fail` gives the error.

```rust
fn parse_age(text: str) -> int! {
    let age = text.to_int()?
    if age < 0 { fail "an age cannot be negative" }
    return age
}

match parse_age("-5") {
    ok(age) => print(age)
    err(problem) => print("sorry, {problem}")   // -> sorry, an age cannot be negative
}
print(parse_age("abc") or 0)                    // -> 0
```

You have three choices, and the compiler makes sure you take one of them:

| Write | What happens if there is an error |
|---|---|
| `load()?` | it is passed on to the caller; in the main file the program ends with the message |
| `load() or x` | `x` is used instead |
| `match load() { ok(v) => ... err(e) => ... }` | you decide |

## 11. Who owns a value

Every list and map has one owner. This is why Kolay needs no garbage collector and why two parts of a program cannot change the same thing by surprise. In daily work there are three ways to hand a value to a function:

```rust
fn total(items: List<int>) -> int => items.sum()        // only looks
fn add_one(mut items: List<int>) => items.push(1)       // changes it
fn finish(take items: List<int>) -> int => items.len()  // takes it over

let mut cart = [5, 10]
add_one(mut cart)
print(total(cart))                                      // -> 16
print(finish(cart))                                     // -> 3
```

After `finish(cart)`, `cart` is gone and using it is an error at compile time. If you still need it, give away a copy: `finish(cart.clone())`. Numbers, `bool` and text are always copied, you never have to think about them.

## 12. Traits and type parameters

A trait says what a type can do. A function can then work with every type that has it.

```rust
trait Animal {
    fn name(self) -> str
    fn greet(self) -> str => "I am a {self.name()}"
}

struct Dog: Animal { fn name(self) -> str => "dog" }
struct Cat: Animal {
    fn name(self) -> str => "cat"
    fn greet(self) -> str => "..."
}

fn meet<T: Animal>(animal: T) => print(animal.greet())
meet(Dog())                                     // -> I am a dog
meet(Cat())                                     // -> ...
```

A list can hold different types together if they share a trait:

```rust
trait Shape { fn area(self) -> float }
struct Square: Shape {
    side: float
    fn area(self) -> float => self.side * self.side
}
struct Circle: Shape {
    r: float
    fn area(self) -> float => math.pi * self.r * self.r
}

let shapes: List<Shape> = [Square(side: 2.0), Circle(r: 1.0)]
for s in shapes { print(s.area().round(2)) }
// -> 4.0
// -> 3.14
```

Type parameters also make your own containers possible: `struct Box<T> { value: T }`.

---

# Real programs

No library below needs an `import`. `kolay doc` lists all of them, and `kolay doc html` explains one.

## 13. Files, json and csv

```rust
fs.write("notes.txt", "milk\nTODO: call Bob\nbread\n")?
let open = fs.lines("notes.txt")?.filter(l => l.starts_with("TODO"))
print(open)                                     // -> ["TODO: call Bob"]
fs.remove("notes.txt")?
```

Json is read straight into your own types. A missing field takes its default, and a wrong one gives an error that names the place.

```rust
struct User { name: str, age: int = 18 }

let users: List<User> = json.parse(r"""[{"name": "Ada", "age": 36}, {"name": "Bob"}]""")?
for u in users { print("{u.name} {u.age}") }
// -> Ada 36
// -> Bob 18
print(json.stringify(users[0]))                 // -> {"name":"Ada","age":36}
```

`csv`, `toml` and `yaml` work the same way:

```rust
struct Sale { product: str, price: float }

let sales: List<Sale> = csv.parse("product,price\npen,1.5\nbook,12.0\n")?
print(sales.map(s => s.price).sum())            // -> 13.5
```

Dates, and other programs:

```rust
let start = date.new(2026, 12, 26)?
print(start.add(weeks: 1).format("%d.%m.%Y"))   // -> 02.01.2027
print(start.days_until(date.new(2027, 1, 1)?))  // -> 6
```

```rust
let branch = process.run("git", ["branch", "--show-current"])?
print("you are on {branch.trim()}")
```

## 14. The internet

Asking for something:

```rust
struct Repo { full_name: str, stargazers_count: int }

let site = http.session(base: "https://api.github.com", headers: ["User-Agent": "my-program"])
let repo: Repo = json.parse(site.get("/repos/rust-lang/rust")?.check()?.body)?
print("{repo.full_name}: {repo.stargazers_count} stars")
```

Finding things in a web page, with the selectors known from CSS:

```rust
let page = html.parse("""
<ul>
  <li class="book"><a href="/dune">Dune</a> <b>12.50</b></li>
  <li class="book"><a href="/emma">Emma</a> <b>8.00</b></li>
</ul>
""")
for book in page.select("li.book") {
    print("{book.first("a")?.text()} costs {book.first("b")?.text()}")
}
// -> Dune costs 12.50
// -> Emma costs 8.00
```

Using a page like a person, in the installed Chrome or Edge:

```rust
let page = browser.open("https://example.com", visible: true)?
page.click("a")?
page.screenshot("page.png")?
```

A server of your own:

```rust
http.serve(8080, req => {
    if req.path == "/" { return http.html("<h1>Hello</h1>") }
    if let user = req.route("/users/:name") {
        return http.json(json.stringify(user))
    }
    return http.Response(body: "not here", status: 404)
})?
```

Requests are answered at the same time. Put `http.escape(...)` around text from visitors before you show it. For https, give the server its certificate: `http.serve(443, handler, host: "0.0.0.0", certificate: fs.read("site.pem")?)`.

For programs that speak neither http nor websocket there are plain connections. This server sends every line back:

```rust
fn talk(c: net.Connection) -> void! {
    while let line = c.read_line()? { c.send("you said {line}\n")? }
}
fn answer_all(l: net.Listener) -> void! {
    while true {
        let c = l.accept()?
        let visitor = spawn talk(c)
    }
}
```

Another program connects to it with `net.connect("127.0.0.1", 9000)?`. With `tls: true` and `certificate:` the connection is encrypted, `net.packets` sends single packets (UDP), and `ws` carries messages to and from web pages.

## 15. A database

SQLite is built in. The database is one file, and there is nothing to install.

```rust
struct Book { title: str, year: int }

let db = sqlite.open(":memory:")?               // or a file name such as "books.db"
db.run("create table books (title text, year int)")?
db.insert("books", Book(title: "Dune", year: 1965))?
db.insert("books", Book(title: "Emma", year: 1815))?

let limit = 1900
let old: List<Book> = db.query("select * from books where year < {limit}")?
print(old.map(b => b.title))                    // -> ["Emma"]
let count: int = db.one("select count(*) from books")?
print(count)                                    // -> 2
```

The value in `{limit}` is sent beside the query and never becomes a part of it. Text from a visitor cannot change what the query does.

## 16. Command line programs

Describe what you want to be given, and the rest is done for you:

```rust
/// Makes copies of a text file
struct Args {
    /// The file to copy
    file: str
    /// How many copies
    count: int = 1
    /// Say what is done
    verbose: bool = false
}

let args: Args = cli.parse()
for i in 1..=args.count {
    fs.copy(args.file, "{args.file}.{i}")?
    if args.verbose { print("copy {i} is ready") }
}
```

```sh
kolay run copy.kly letter.txt --count 3 --verbose
kolay run copy.kly --help
```

`console` asks questions, hides passwords and prints colors and tables. `log` writes messages with the time.

## 17. Many things at the same time

The easy way: `parallel_map` works like `map` but uses all cores.

```rust
fn slow_square(n: int) -> int {
    time.sleep(0.1)
    return n * n
}
print([1, 2, 3, 4].parallel_map(slow_square))   // -> [1, 4, 9, 16]
```

`spawn` starts a task, `wait` gives its result:

```rust
let first = spawn (0..1_000).sum()
let second = spawn (1_000..2_000).sum()
print(first.wait() + second.wait())             // -> 1999000
```

Tasks change a common value through `Shared`, and send each other messages through a `Channel`:

```rust
let total = Shared(0)
[1, 2, 3].parallel_map(n => total.with(mut t => t += n))
print(total.get())                              // -> 6
```

A program in which two tasks could change the same value unprotected does not compile. There is no `async` and no `await`.

## 18. Passwords and secrets

Only methods that are safe today are offered, so there is little to get wrong.

```rust
let stored = crypto.hash_password("correct horse")   // keep this, never the password
print(crypto.check_password("correct horse", stored))   // -> true
print(crypto.check_password("wrong", stored))           // -> false

let key = crypto.new_key()
let secret = crypto.encrypt("meet at nine", key)?
print(crypto.decrypt(secret, key)?)                     // -> meet at nine
print(hash.sha256("abc").slice(0, 8))                   // -> ba7816bf
```

## 19. Several files and packages

Every file is a module. What others may use is marked with `pub`.

```
// tools.kly
pub fn half(n: int) -> int => n / 2

// main.kly
import tools
print(tools.half(10))
```

Others have written packages you can use:

```sh
kolay add someone/weather
kolay add someone/weather --allow net
```

A package can only compute. If it wants to reach your files, the internet or other programs, you are asked first, and a package that goes beyond what you allowed does not compile. See [package permissions](language.md#package-permissions).

## 20. Tests, tools and sharing

Tests are written next to the code:

```rust
fn is_leap(year: int) -> bool => year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)

test "leap years" {
    assert(is_leap(2024))
    assert(!is_leap(1900))
}
```

```sh
kolay test main.kly        # runs the tests
kolay fmt main.kly         # tidies up spaces
kolay build main.kly       # makes a program that runs without kolay
kolay doc str              # explains a type or a library
```

---

# Coming from another language

| | Python | JavaScript | Kolay |
|---|---|---|---|
| Variable | `x = 5` | `let x = 5` | `let mut x = 5` |
| Constant value | | `const x = 5` | `let x = 5` |
| Value in a text | `f"{x} items"` | `` `${x} items` `` | `"{x} items"` |
| Function | `def f(a): return a * 2` | `function f(a) { return a * 2 }` | `fn f(a: int) -> int => a * 2` |
| Short function | `lambda x: x + 1` | `x => x + 1` | `x => x + 1` |
| Counting loop | `for i in range(10):` | `for (let i = 0; i < 10; i++)` | `for i in 0..10 { }` |
| Transform a list | `[f(x) for x in items]` | `items.map(f)` | `items.map(f)` |
| Dictionary | `{"a": 1}` | `{a: 1}` or `Map` | `["a": 1]` |
| Nothing | `None` | `null`, `undefined` | `none`, only where the type has `?` |
| Errors | `try` / `except` | `try` / `catch` | `?`, `or`, `match` |
| And, or, not | `and`, `or`, `not` | `&&`, `\|\|`, `!` | `&&`, `\|\|`, `!` |
| Class | `class User:` | `class User {}` | `struct User { }` |

# Common mistakes

| You wrote | The compiler says | Write |
|---|---|---|
| `let n = 1` and then `n += 1` | it cannot be changed | `let mut n = 1` |
| `"a" + "b"` | texts are not joined with `+` | `"{a}{b}"` |
| `total / 2` with a decimal variable and a whole one | the types are different | `total / float(count)` |
| `fs.read("a.txt").len()` | a possible error is not handled | `fs.read("a.txt")?.len()` |
| `let b = a` with a list, and then `a` | it was given away | `let b = a.clone()` |
| `return x` in a branch that should give a value | the function ends there | only `x` in the last line |
| `add_one(cart)` for a `mut` parameter | the mark is missing | `add_one(mut cart)` |

Each message shows the place and suggests a fix. In VS Code, `Ctrl+.` applies it.
