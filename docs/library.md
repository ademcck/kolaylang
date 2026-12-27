# The standard library

This file is written by `kolay doc --markdown`. None of the libraries need an `import`. `T!` can fail, `T?` can be missing, and values with `=` can be left out or given by name.

## Everywhere

Can be called anywhere.

```
// Prints the value and ends the line.
print(value)
// Drops the decimal part.
int(x: float) -> int
// Converts an int to a float.
float(x: int) -> float
// Converts a number from 0 to 255 to a byte.
byte(x: int) -> byte
// Asks a question and gives the answer, or none if the input has ended.
input(question: str = "") -> str?
// Stops the program with a message.
stop(message: str)
// Stops the program if the condition is false. Used in tests.
assert(ok: bool)
// Lets several tasks change the same value.
Shared(value: T) -> Shared<T>
// Sends messages between tasks.
Channel() -> Channel<T>
// An address that comes from C. Only used with C libraries.
Ptr() -> Ptr
```

## `str`

What can be done with a value of type str, written as value.name(...).

```
// Number of characters.
len() -> int
// Number of bytes in memory.
byte_len() -> int
// Is it empty?
is_empty() -> bool
// Does it contain this text?
contains(text: str) -> bool
// Does it start with this?
starts_with(text: str) -> bool
// Does it end with this?
ends_with(text: str) -> bool
// Removes spaces from both ends.
trim() -> str
// Converts to upper case. For the Turkish rules: to_upper("tr")
to_upper(lang: str) -> str
// Converts to lower case. For the Turkish rules: to_lower("tr")
to_lower(lang: str) -> str
// Replaces every occurrence.
replace(old: str, new: str) -> str
// Converts to int, fails if it is not a number.
to_int() -> int!
// Converts to float, fails if it is not a number.
to_float() -> float!
// Splits into lines.
lines() -> List<str>
// Splits into characters.
chars() -> List<str>
// Splits at the given text.
split(by: str) -> List<str>
// Returns a copy.
clone() -> str
// The part from one position to another, 'to' not included. A negative position counts from the end.
slice(from: int, to: int? = none) -> str
// The position of the first match, or none.
index_of(part: str) -> int?
// The position of the last match, or none.
last_index_of(part: str) -> int?
// How many times the part appears.
count_of(part: str) -> int
// Repeats the text.
repeat(times: int) -> str
// Fills the start until the text has this many characters: "7".pad_left(3, "0") is "007".
pad_left(width: int, with: str = " ") -> str
// Fills the end until the text has this many characters.
pad_right(width: int, with: str = " ") -> str
// Fills both sides until the text has this many characters.
center(width: int, with: str = " ") -> str
// Removes spaces, or the given characters, from both ends.
strip(chars: str = "") -> str
// Removes spaces, or the given characters, from the start.
trim_start(chars: str = "") -> str
// Removes spaces, or the given characters, from the end.
trim_end(chars: str = "") -> str
// Removes this start if the text has it.
remove_prefix(start: str) -> str
// Removes this end if the text has it.
remove_suffix(end: str) -> str
// Makes the first letter upper case and the rest lower case.
capitalize() -> str
// Makes the first letter of every word upper case.
title() -> str
// Splits at spaces and line ends, however many there are.
words() -> List<str>
// The parts before and after the first match, or none: "a=b=c".split_once("=") is ("a", "b=c").
split_once(by: str) -> (str, str)?
// Replaces only the first match.
replace_first(old: str, new: str) -> str
// The characters in the opposite order.
reversed() -> str
// Are all characters digits from 0 to 9?
is_digits() -> bool
// Are all characters letters?
is_letters() -> bool
// Are all characters spaces, tabs or line ends?
is_blank() -> bool
// Same text, if upper and lower case do not matter?
equals_ignore_case(other: str) -> bool
// The number of the first character: "A".code() is 65.
code() -> int
// The bytes of the text as UTF-8.
to_bytes() -> List<byte>
```

## `int`

What can be done with a value of type int, written as value.name(...).

```
// The number without its sign.
abs() -> int
// The number to the power: 2.pow(10) is 1024. Stops the program if the result does not fit.
pow(power: int) -> int
// The number, but not below 'low' and not above 'high'.
clamp(low: int, high: int) -> int
// Writes the number with this text between thousands: 1234567.group() is "1,234,567".
group(with: str = ",") -> str
// Writes the number in another base: 255.to_base(16) is "ff".
to_base(base: int) -> str
// The character with this number: 65.to_char() is "A".
to_char() -> str!
// The bits that are 1 in both numbers.
bit_and(other: int) -> int
// The bits that are 1 in at least one of the numbers.
bit_or(other: int) -> int
// The bits that are different in the two numbers.
bit_xor(other: int) -> int
// Every bit turned over.
bit_not() -> int
// Moves the bits to the left. Those that fall off the end are lost.
shift_left(count: int) -> int
// Moves the bits to the right and keeps the sign.
shift_right(count: int) -> int
// How many bits are 1.
count_ones() -> int
```

## `float`

What can be done with a value of type float, written as value.name(...).

```
// Rounds to the given number of decimal places.
round(digits: int = 0) -> float
// Returns a copy.
clone() -> float
// The largest whole number that is not above it.
floor() -> float
// The smallest whole number that is not below it.
ceil() -> float
// The number without its sign.
abs() -> float
// The number to the power.
pow(power: float) -> float
// The number, but not below 'low' and not above 'high'.
clamp(low: float, high: float) -> float
// Is it "not a number"? For example the result of 0.0 / 0.0.
is_nan() -> bool
// Writes the number with exactly this many decimals: 1234.5.format(2, group: ",") is "1,234.50".
format(digits: int, group: str = "", point: str = ".") -> str
```

## `List`

What can be done with a value of type List, written as value.name(...).

```
// Number of items.
len() -> int
// Is it empty?
is_empty() -> bool
// Adds to the end.
push(value: T)
// Removes and returns the last item.
pop() -> T?
// Inserts at the given position.
insert(index: int, value: T)
// Removes and returns the item at the given position.
remove(index: int) -> T
// Removes all items.
clear()
// Sorts the list itself, smallest first.
sort()
// Returns a sorted copy.
sorted() -> List<T>
// Reverses the list itself.
reverse()
// Swaps two items.
swap(a: int, b: int)
// Returns none if there is no item at that position.
get(index: int) -> T?
// The first item.
first() -> T?
// The last item.
last() -> T?
// Is this value in the list?
contains(value: T) -> bool
// Joins the strings with this text between them.
join(between: str) -> str
// Transforms each item: items.map(x => x * 2)
map(f: fn(T) -> U) -> List<U>
// Keeps the items that match: items.filter(x => x > 3)
filter(f: fn(T) -> bool) -> List<T>
// Counts the matches.
count(f: fn(T) -> bool) -> int
// Adds up the numbers.
sum() -> T
// Does at least one item match?
any(f: fn(T) -> bool) -> bool
// Do all of them match?
all(f: fn(T) -> bool) -> bool
// The first item that matches.
find(f: fn(T) -> bool) -> T?
// Combines the items into one value: items.fold(0, (a, x) => a + x)
fold(start: U, f: fn(U, T) -> U) -> U
// The smallest item.
min() -> T?
// The largest item.
max() -> T?
// Same as map, but spreads the work over all cores.
parallel_map(f: fn(T) -> U) -> List<U>
// Returns a copy.
clone() -> List<T>
// The first 'count' items.
take(count: int) -> List<T>
// Everything after the first 'count' items.
skip(count: int) -> List<T>
// The items from one position to another, 'to' not included. A negative position counts from the end.
slice(from: int, to: int? = none) -> List<T>
// Adds all items of another list to the end.
extend(items: List<T>)
// Removes every item that matches.
remove_if(f: fn(T) -> bool)
// Sorts the list itself by a value taken from each item: users.sort_by(u => u.age)
sort_by(f: fn(T) -> K, down: bool = false)
// A copy sorted by a value taken from each item: users.sorted_by(u => u.age, down: true)
sorted_by(f: fn(T) -> K, down: bool = false) -> List<T>
// A copy in the opposite order.
reversed() -> List<T>
// The position of the first equal item, or none.
index_of(value: T) -> int?
// The position of the first item that matches, or none.
position(f: fn(T) -> bool) -> int?
// The item that gives the smallest value: users.min_by(u => u.age)
min_by(f: fn(T) -> K) -> T?
// The item that gives the largest value: users.max_by(u => u.age)
max_by(f: fn(T) -> K) -> T?
// Each item once, in the order they first appear.
unique() -> List<K>
// The items as a Set, each one once.
to_set() -> Set<K>
// How many times each item appears: ["a", "b", "a"].counts() is ["a": 2, "b": 1].
counts() -> Map<K, int>
// Puts items with the same key together: words.group_by(w => w.len())
group_by(f: fn(T) -> K) -> Map<K, List<T>>
// Makes a Map in which every item can be found by its key: users.to_map(u => u.name)
to_map(f: fn(T) -> K) -> Map<K, T>
// The matching items and the others: let (even, odd) = numbers.partition(n => n % 2 == 0)
partition(f: fn(T) -> bool) -> (List<T>, List<T>)
// Splits into lists of 'size' items, the last one can be shorter.
chunks(size: int) -> List<List<T>>
// Pairs the items of two lists, as many as the shorter one has.
zip(other: List<U>) -> List<(T, U)>
// Turns each item into a list and joins the lists.
flat_map(f: fn(T) -> List<U>) -> List<U>
// The average of the numbers. An empty list gives 0.
average() -> float
// Bytes to text. Fails if they are not valid UTF-8.
to_text() -> str!
// Bytes as text such as "48656c6c6f".
to_hex() -> str
```

## `Map`

What can be done with a value of type Map, written as value.name(...).

```
// Number of entries.
len() -> int
// Is it empty?
is_empty() -> bool
// Is this key present?
contains(key: K) -> bool
// Returns none if the key is missing.
get(key: K) -> V?
// Removes the entry and returns its value.
remove(key: K) -> V?
// Removes all entries.
clear()
// The keys, in insertion order.
keys() -> List<K>
// The values, in insertion order.
values() -> List<V>
// Transforms each entry: ages.map((name, age) => age)
map(f: fn(K, V) -> U) -> List<U>
// Keeps the entries that match, followed by count or map.
filter(f: fn(K, V) -> bool)
// Counts the matches.
count(f: fn(K, V) -> bool) -> int
// Does at least one entry match?
any(f: fn(K, V) -> bool) -> bool
// Do all of them match?
all(f: fn(K, V) -> bool) -> bool
// Returns a copy.
clone() -> Map<K, V>
// Adds all entries of another Map. For keys in both, the new value stays.
merge(other: Map<K, V>)
// The entries as a list of (key, value).
to_list() -> List<(K, V)>
// A copy ordered by a value taken from each entry: ages.sorted_by((name, age) => age)
sorted_by(f: fn(K, V) -> O, down: bool = false) -> Map<K, V>
```

## `Set`

What can be done with a value of type Set, written as value.name(...).

```
// Number of items.
len() -> int
// Is it empty?
is_empty() -> bool
// Is this item in the Set?
contains(item: T) -> bool
// Puts the item in. Returns false if it was already there.
add(item: T) -> bool
// Takes the item out. Returns false if it was not there.
remove(item: T) -> bool
// Removes all items.
clear()
// The items, in insertion order.
to_list() -> List<T>
// Transforms each item: names.map(n => n.len())
map(f: fn(T) -> U) -> List<U>
// The items that match, as a list.
filter(f: fn(T) -> bool) -> List<T>
// Counts the matches.
count(f: fn(T) -> bool) -> int
// Does at least one item match?
any(f: fn(T) -> bool) -> bool
// Do all of them match?
all(f: fn(T) -> bool) -> bool
// Returns a copy.
clone() -> Set<T>
// The items that are in at least one of the two.
union(other: Set<T>) -> Set<T>
// The items that are in both.
common(other: Set<T>) -> Set<T>
// The items that are not in the other one.
minus(other: Set<T>) -> Set<T>
// Are all the items also in the other one?
is_part_of(other: Set<T>) -> bool
```

## `Task`

What can be done with a value of type Task, written as value.name(...).

```
// Waits for the task to finish and returns its result.
wait() -> T
// Is the task finished?
is_done() -> bool
// A second handle to the same task.
clone() -> Task<T>
```

## `Shared`

What can be done with a value of type Shared, written as value.name(...).

```
// A copy of the value inside.
get() -> T
// Replaces the value inside.
set(value: T)
// Locks the value and works on it: total.with(mut n => n += 1)
with(f: fn(mut T) -> U) -> U
// A second owner that shares the same value.
clone() -> Shared<T>
```

## `Channel`

What can be done with a value of type Channel, written as value.name(...).

```
// Puts a value into the channel.
send(value: T)
// Waits for a value, returns none if the channel is closed.
receive() -> T?
// Closes the channel, anyone waiting is released.
close()
// A second handle to the same channel.
clone() -> Channel<T>
```

## `Ptr`

What can be done with a value of type Ptr, written as value.name(...).

```
// Is the address null?
is_null() -> bool
// Returns a copy.
clone() -> Ptr
```

## `base64`

Writes bytes with letters and digits. It hides nothing, for secrets use 'crypto'.

```
// A text as base64. With 'url' the result can be used in web addresses.
base64.encode(text: str, url: bool = false) -> str
// The text behind a base64 text, of either form.
base64.decode(text: str) -> str!
// Bytes as base64.
base64.encode_bytes(data: List<byte>, url: bool = false) -> str
// The bytes behind a base64 text.
base64.decode_bytes(text: str) -> List<byte>!
```

## `browser`

Opens a real browser and uses it the way a person does. It works with Chrome, Edge or Chromium, whichever is installed. For pages that do not need a browser 'http' and 'html' are faster. Elements are named by CSS selectors, or by their text: "text=Sign in". Every action waits until its element is there.

```
// An open page
struct browser.Page
    id: str
    // Goes to an address and waits until the page is loaded.
    .go(self, url: str) -> void!
    // Clicks an element: page.click("button.buy") or page.click("text=Buy")
    .click(self, element: str) -> void!
    // Clicks twice.
    .double_click(self, element: str) -> void!
    // Moves the mouse over an element, for menus that open this way.
    .hover(self, element: str) -> void!
    // Replaces the content of an input field by this text.
    .fill(self, element: str, text: str) -> void!
    // Presses a key such as "Enter", "Tab", "Escape", "ArrowDown" or "a".
    .press(self, key: str) -> void!
    // Chooses from a list, by the text that is shown or by the value.
    .choose(self, element: str, option: str) -> void!
    // Puts files into a file field.
    .upload(self, element: str, files: List<str>) -> void!
    // The visible text of an element.
    .text(self, element: str = "body") -> str!
    // The text of all elements that fit.
    .texts(self, element: str) -> List<str>!
    // What is written in an input field.
    .value(self, element: str) -> str!
    // Is there such an element right now? This does not wait.
    .has(self, element: str) -> bool!
    // Waits until such an element is visible.
    .wait(self, element: str, seconds: float = 10.0) -> void!
    // Waits until no such element is visible any more.
    .wait_gone(self, element: str, seconds: float = 10.0) -> void!
    // The page as it is now, to search it with select, first and table: page.read()?.select("tr")
    .read(self) -> html.Element!
    // The page as it is now, as text.
    .html(self) -> str!
    .title(self) -> str!
    .url(self) -> str!
    // Runs JavaScript in the page and gives its result: page.run("window.scrollTo(0, 5000)")
    .run(self, js: str) -> json.Value!
    // Goes back to the page before.
    .back(self) -> void!
    // Loads the page again.
    .reload(self) -> void!
    // Saves a picture of the page as png. With 'full' also the part below the window.
    .screenshot(self, path: str, full: bool = false) -> void!
    // Saves the page as pdf.
    .pdf(self, path: str) -> void!
    // The size of the window, to see a page as a phone shows it.
    .resize(self, width: int, height: int) -> void!
    // The cookies of the page by name.
    .cookies(self) -> Map<str, str>!
    // Opens another page in the same browser. Both are signed in to the same sites.
    .tab(self, url: str = "about:blank") -> Page!
    // Closes this page. The browser itself ends when no page is held any more.
    .close(self) -> void!
// Starts a browser and opens a page. It works in the background, with 'visible' you can watch it. 'profile' is a folder that keeps sign-ins for the next time, 'path' is the browser to use, 'options' are passed to it.
browser.open(url: str = "about:blank", visible: bool = false, profile: str = "", path: str = "", options: List<str> = []) -> Page!
```

## `bytes`

Reads and writes the numbers inside binary data. Bytes themselves are a List<byte>, see also text.to_bytes(), data.to_text() and data.to_hex().

```
// The bytes written as "48656c6c6f". Spaces are skipped.
bytes.from_hex(text: str) -> List<byte>!
// A number as 1 to 8 bytes, the smallest part first. With 'big' the largest part comes first.
bytes.from_int(n: int, size: int = 8, big: bool = false) -> List<byte>
// The number in 'size' bytes that start at this position. Without 'signed' it is never negative.
bytes.to_int(data: List<byte>, at: int = 0, size: int = 8, big: bool = false, signed: bool = false) -> int!
// A float as 8 bytes, or 4 with less precision.
bytes.from_float(x: float, size: int = 8, big: bool = false) -> List<byte>
// The float in 8 or 4 bytes that start at this position.
bytes.to_float(data: List<byte>, at: int = 0, size: int = 8, big: bool = false) -> float!
```

## `cli`

Reads the program's arguments. The names, types and defaults of a struct's fields become the options, and the /// lines above them the help text.

```
// Reads the program's arguments into a struct: let args: Args = cli.parse()
cli.parse() -> T
// Same as parse, but reads the given list and does not end the program.
cli.parse_from(args: List<str>) -> T!
```

## `console`

The keyboard and the screen.

```
// Writes the text without ending the line.
console.write(text: str)
// Writes the text to the error output, which is not mixed with the results of the program.
console.error(text: str)
// Asks a question and gives the answer, or none if the input has ended. The same as input(question).
console.ask(question: str = "") -> str?
// Asks for a password. What is typed is not shown.
console.password(question: str = "Password: ") -> str?
// Asks a yes or no question. An empty answer means the default.
console.confirm(question: str, default: bool = false) -> bool
// Everything that is written to the program, until the input ends.
console.read_all() -> str!
// All lines that are written to the program.
console.lines() -> List<str>!
// Colors the text if it goes to a screen: console.style("done", "bold green"). Also: red yellow blue magenta cyan gray dim italic underline, and "on red" for the background.
console.style(text: str, style: str) -> str
// Puts rows into aligned columns: print(console.table([["Ada", "36"]], header: ["name", "age"]))
console.table(rows: List<List<str>>, header: List<str> = []) -> str
// Is the output a screen, and not a file or another program?
console.is_screen() -> bool
// How many characters fit in one line of the screen.
console.width() -> int
// Clears the screen.
console.clear()
```

## `crypto`

Passwords, secrets and signatures. It uses reviewed libraries and offers only choices that are safe today.

```
// Turns a password into a text that can be stored. The password cannot be found from it (Argon2id).
crypto.hash_password(password: str) -> str
// Does the password belong to this stored text?
crypto.check_password(password: str, stored: str) -> bool
// A text nobody can guess, for sign-in links and api keys. It can be used in web addresses.
crypto.token(bytes: int = 32) -> str
// A code made of digits, for messages such as "your code is 402913".
crypto.code(digits: int = 6) -> str
// Random bytes nobody can guess.
crypto.random_bytes(count: int) -> List<byte>
// A new key for encrypt and decrypt. Keep it secret, whoever has it can read everything.
crypto.new_key() -> str
// Encrypts a text with a key from new_key. A changed text is noticed while decrypting (XChaCha20-Poly1305).
crypto.encrypt(text: str, key: str) -> str!
// Opens what encrypt made. Fails if the key is wrong or the text was changed.
crypto.decrypt(secret: str, key: str) -> str!
// Encrypts bytes, such as a file.
crypto.encrypt_bytes(data: List<byte>, key: str) -> str!
// Opens what encrypt_bytes made.
crypto.decrypt_bytes(secret: str, key: str) -> List<byte>!
// Encrypts a text with a password that a person remembers. It is slow on purpose, so that guessing takes long.
crypto.encrypt_with_password(text: str, password: str) -> str
// Opens what encrypt_with_password made.
crypto.decrypt_with_password(secret: str, password: str) -> str!
// Two keys that belong together: the private one signs, the public one only checks (Ed25519).
struct crypto.Keys
    private: str
    public: str
// Makes a new pair of keys for sign and verify.
crypto.new_keys() -> Keys
// Signs a text, so that others can check who wrote it and that it was not changed.
crypto.sign(text: str, private: str) -> str!
// Was this text signed by the owner of this public key?
crypto.verify(text: str, signature: str, public: str) -> bool
// Compares two secrets without telling through the time it takes how much of them is right.
crypto.equals(a: str, b: str) -> bool
```

## `csv`

Reads and writes tables such as those of Excel. Files are read with fs.read first.

```
// Structs and maps are filled by the names in the first row: let users: List<User> = csv.parse(text)? For List<List<str>> and tuples every row counts.
csv.parse(text: str, separator: str = ",") -> List<T>!
// Writes rows as csv. For structs and maps the names come first.
csv.stringify(rows: List<T>, separator: str = ",") -> str
```

## `date`

Calendar dates, clock times and time zones.

```
// A moment in a time zone. It never changes, the methods give a new one.
struct date.Date
    year: int
    month: int
    day: int
    hour: int = 0
    minute: int = 0
    second: int = 0
    nanosecond: int = 0
    // Such as "Europe/Istanbul", or "+03:00" if only the difference is known
    zone: str = "UTC"
    // Seconds between this zone and UTC at this moment
    offset: int = 0
    // Writes the date with a pattern: %Y year, %m month, %d day, %H hour, %M minute, %S second, %A weekday, %B month name, %Z zone.
    .format(self, pattern: str = "%Y-%m-%d %H:%M:%S") -> str
    // The form computers exchange: 2026-12-26T19:20:00+03:00
    .iso(self) -> str
    // Seconds since 1970, same for every time zone.
    .unix(self) -> float
    // A later date, or an earlier one if the numbers are negative: d.add(months: 1, days: -1)
    .add(self, days: int = 0, hours: int = 0, minutes: int = 0, seconds: int = 0, weeks: int = 0, months: int = 0, years: int = 0) -> Date
    // The same moment on the clocks of another place: d.to_zone("America/New_York")
    .to_zone(self, zone: str) -> Date!
    // The start of its "year", "month", "week", "day", "hour" or "minute".
    .start_of(self, unit: str) -> Date
    // 1 is Monday and 7 is Sunday.
    .weekday(self) -> int
    // The number of the week in its year (ISO 8601).
    .week(self) -> int
    // 1 is the first of January.
    .day_of_year(self) -> int
    // 28, 29, 30 or 31.
    .days_in_month(self) -> int
    .is_before(self, other: Date) -> bool
    .is_after(self, other: Date) -> bool
    // The same moment, even if the zones are different.
    .is_same(self, other: Date) -> bool
    // Seconds from this moment to the other, negative if the other is earlier.
    .seconds_until(self, other: Date) -> float
    // Days on the calendar from this date to the other, clock times do not matter.
    .days_until(self, other: Date) -> int
// The current date and time, in the zone of this computer or in the given one.
date.now(zone: str = "") -> Date
// The current date and time in UTC.
date.utc() -> Date
// The start of this day.
date.today(zone: str = "") -> Date
// Makes a date and checks that it exists: date.new(2026, 12, 26, 19, 30)
date.new(year: int, month: int, day: int, hour: int = 0, minute: int = 0, second: int = 0, zone: str = "") -> Date!
// Reads a date. Without a pattern it understands forms such as 2026-12-26, 2026-12-26 19:30 and 2026-12-26T19:30:00Z.
date.parse(text: str, pattern: str = "", zone: str = "") -> Date!
// Makes a date from seconds since 1970, such as time.now().
date.from_unix(seconds: float, zone: str = "") -> Date
// Writes a length of time to be read: date.duration(3725.0) is "1h 2m 5s".
date.duration(seconds: float) -> str
```

## `env`

The program's arguments, settings and computer.

```
// The arguments given to the program.
env.args() -> List<str>
// The value of an environment setting, or none.
env.get(name: str) -> str?
// Changes a setting for this program and the programs it starts.
env.set(name: str, value: str)
// All environment settings.
env.all() -> Map<str, str>
// Reads the settings in the '.env' file of the current folder. Settings that already exist stay. Gives how many were added.
env.load() -> int!
// The operating system: "windows", "linux" or "macos".
env.os() -> str
// The kind of processor, for example "x86_64" or "aarch64".
env.arch() -> str
// How many things the processor can do at the same time.
env.cores() -> int
// The home folder of the user, or none.
env.home() -> str?
// The number of this program in the operating system.
env.pid() -> int
```

## `fs`

Files and folders.

```
// What is known about a file or folder
struct fs.Info
    path: str
    size: int
    is_dir: bool
    is_link: bool
    // When it was last changed, in seconds. date.from_unix(info.modified) makes a date of it.
    modified: float
    read_only: bool
// Reads the whole text of the file.
fs.read(path: str) -> str!
// Writes the text to the file, replacing what was there.
fs.write(path: str, text: str) -> void!
// Adds the text to the end of the file. If there is no file, it is created.
fs.append(path: str, text: str) -> void!
// The lines of the file.
fs.lines(path: str) -> List<str>!
// Reads the file as bytes, for pictures and other files that are not text.
fs.read_bytes(path: str) -> List<byte>!
// Writes the bytes to the file, replacing what was there.
fs.write_bytes(path: str, data: List<byte>) -> void!
// Is there a file or folder at this path?
fs.exists(path: str) -> bool
// Is it a file?
fs.is_file(path: str) -> bool
// Is it a folder?
fs.is_dir(path: str) -> bool
// The size of the file in bytes.
fs.size(path: str) -> int!
// Size, date and kind of a file or folder.
fs.info(path: str) -> Info!
// The files and folders inside a folder, sorted, with the path of the folder in front.
fs.list(path: str = ".") -> List<str>!
// All files inside a folder and the folders in it.
fs.walk(path: str = ".") -> List<str>!
// The files that match a pattern: fs.glob("pictures/**/*.png"). '*' is any name, '**' any folders, '?' one character.
fs.glob(pattern: str) -> List<str>!
// Creates the folder and the folders above it. It is fine if it is already there.
fs.make_dir(path: str) -> void!
// Deletes a file or an empty folder.
fs.remove(path: str) -> void!
// Deletes a folder with everything in it.
fs.remove_all(path: str) -> void!
// Copies a file, or a folder with everything in it.
fs.copy(from: str, to: str) -> void!
// Moves or renames a file or folder.
fs.move(from: str, to: str) -> void!
// The folder the program runs in.
fs.current_dir() -> str!
// The full path, starting from the root of the disk.
fs.absolute(path: str) -> str!
// Creates a new empty folder for temporary files and gives its path. Delete it with fs.remove_all.
fs.temp_dir() -> str!
```

## `gzip`

Makes data smaller. For archives with several files see 'zip'.

```
// Makes the data smaller.
gzip.compress(data: List<byte>) -> List<byte>
// The original of compressed data. 'limit' is the largest size accepted, because a few bytes can hide gigabytes.
gzip.decompress(data: List<byte>, limit: int = 1000000000) -> List<byte>!
```

## `hash`

Fingerprints of texts and files, to compare them or to notice a change. Passwords are not hashed with these but with crypto.hash_password.

```
// The usual choice: 64 letters and digits that are practically never the same for two texts.
hash.sha256(text: str) -> str
// Twice as long as sha256.
hash.sha512(text: str) -> str
// The newer standard family.
hash.sha3(text: str) -> str
// As safe as sha256 and much faster.
hash.blake3(text: str) -> str
// Broken, two different files can be made with the same result. Only for comparing with old lists.
hash.md5(text: str) -> str
// Broken, only for comparing with old lists.
hash.sha1(text: str) -> str
// A short number that notices accidental damage, not deliberate changes.
hash.crc32(text: str) -> int
// The hash of bytes. The kind is "sha256", "sha512", "sha3", "blake3", "sha1" or "md5".
hash.of(data: List<byte>, kind: str = "sha256") -> str
// The hash of a file, read piece by piece, so its size does not matter.
hash.file(path: str, kind: str = "sha256") -> str!
// Shows that a text comes from someone who knows the key: what services expect as the signature of a request. The kind is "sha256", "sha512" or "sha1".
hash.hmac(key: str, text: str, kind: str = "sha256") -> str
```

## `html`

Finds things in web pages. Pages are read the way browsers do it, so broken ones are fine too. Elements are found with CSS selectors such as "div.price > a[href]".

```
// An element of a page
struct html.Element
    id: int
    // All elements inside this one that fit the selector: page.select("ul.menu a")
    .select(self, css: str) -> List<Element>
    // The first element inside this one that fits the selector, or none.
    .first(self, css: str) -> Element?
    // Does the element itself fit the selector?
    .fits(self, css: str) -> bool
    // The nearest element around this one that fits the selector.
    .closest(self, css: str) -> Element?
    // The text a reader sees, without tags and extra spaces.
    .text(self) -> str
    // All text exactly as it is written.
    .raw_text(self) -> str
    // The value of an attribute: link.attr("href")
    .attr(self, name: str) -> str?
    // All attributes with their values.
    .attrs(self) -> Map<str, str>
    // The name of the element, such as "div".
    .name(self) -> str
    // The element as text, with its tags. With 'inside' only what is between them.
    .html(self, inside: bool = false) -> str
    // The element around this one.
    .parent(self) -> Element?
    // The next element beside this one.
    .next(self) -> Element?
    // The element before this one.
    .previous(self) -> Element?
    // The elements directly inside this one.
    .children(self) -> List<Element>
    // The addresses of all links inside, each once. With 'base', the page's own address, they are complete.
    .links(self, base: str = "") -> List<str>
    // The cells of a table as rows of texts.
    .table(self) -> List<List<str>>
// Reads a page: let page = html.parse(http.get(address)?.body)
html.parse(text: str) -> Element
// Makes a text safe to put into a page, so that it is shown and not run.
html.escape(text: str) -> str
// The text of a piece of html without the tags.
html.to_text(text: str) -> str
```

## `http`

The client that asks for pages and the server that answers.

```
// A request received by the server
struct http.Request
    method: str
    path: str
    params: Map<str, str>
    headers: Map<str, str>
    body: str
    // The body as it came, if it is not text
    data: List<byte>
    // A value after '?' in the address.
    .query(self, name: str) -> str?
    .header(self, name: str) -> str?
    // The bytes of the body, text or not.
    .bytes(self) -> List<byte>
    // The text fields of a form sent by a page.
    .form(self) -> Map<str, str>
    // The files sent with a form, by the name of their field.
    .files(self) -> Map<str, File>
    // The cookies the browser sent.
    .cookies(self) -> Map<str, str>
    // Compares the path with a pattern and gives the values in it: req.route("/users/:id") is ["id": "5"] for /users/5, and none if it does not fit.
    .route(self, pattern: str) -> Map<str, str>?
// The response to a request: a downloaded page or what a server sends
struct http.Response
    body: str = ""
    status: int = 200
    headers: Map<str, str> = [:]
    // The body as it came, if it is not text, for example a picture
    data: List<byte> = []
    // The address the page came from, after following redirects
    url: str = ""
    .header(self, name: str) -> str?
    .is_ok(self) -> bool
    // Fails if the status is an error such as 404: http.get(url)?.check()?.body
    .check(self) -> Response!
    // The bytes of the body, text or not.
    .bytes(self) -> List<byte>
    // The same response that also stores a cookie in the browser. Without 'days' it lasts until the browser is closed.
    .with_cookie(self, name: str, value: str, days: int = 0, secure: bool = false) -> Response
// A file that is sent with a form
struct http.File
    name: str
    data: List<byte>
    // Such as "image/png". If it is empty it is found from the name.
    kind: str = ""
// Remembers cookies between requests, and sends the same headers with all of them
struct http.Session
    headers: Map<str, str>
    base: str
    // Asks for a page.
    .get(self, url: str, params: Map<str, str> = [:], headers: Map<str, str> = [:], timeout: float = 30.0) -> Response!
    // Sends data: a text, a form or json.
    .post(self, url: str, body: str = "", form: Map<str, str> = [:], json: str = "", files: Map<str, File> = [:], headers: Map<str, str> = [:], timeout: float = 30.0) -> Response!
    // Makes any kind of request.
    .send(self, method: str, url: str, body: str = "", headers: Map<str, str> = [:], params: Map<str, str> = [:], form: Map<str, str> = [:], json: str = "", data: List<byte> = [], files: Map<str, File> = [:], timeout: float = 30.0, redirects: int = 10, retries: int = 0) -> Response!
    // The cookies collected so far.
    .cookies(self) -> Map<str, str>
// Starts a session: let site = http.session(headers: ["Authorization": "Bearer {key}"], base: "https://api.example.com") 'proxy' is the computer to go through, such as "http://host:8080" or "socks5://host:1080"; without it the settings of the system count, and "none" goes directly. 'trust' replaces the known certificates by the ones in this PEM text, for servers with a certificate of their own: trust: fs.read("company.pem")? 'certificate' is the PEM text with your own certificate and private key, for servers that ask who you are.
http.session(headers: Map<str, str> = [:], base: str = "", proxy: str = "", trust: str = "", certificate: str = "") -> Session
// Asks for a page. The response also comes for errors such as 404, look at its status or use check().
http.get(url: str, headers: Map<str, str> = [:], params: Map<str, str> = [:], timeout: float = 30.0) -> Response!
// Sends data: http.post(url, "text"), http.post(url, form: ["name": "Ada"]) or http.post(url, json: json.stringify(user)).
http.post(url: str, body: str = "", headers: Map<str, str> = [:], form: Map<str, str> = [:], json: str = "", files: Map<str, File> = [:], timeout: float = 30.0) -> Response!
// Replaces what is at the address.
http.put(url: str, body: str = "", headers: Map<str, str> = [:], json: str = "", timeout: float = 30.0) -> Response!
// Changes a part of what is at the address.
http.patch(url: str, body: str = "", headers: Map<str, str> = [:], json: str = "", timeout: float = 30.0) -> Response!
// Deletes what is at the address.
http.delete(url: str, headers: Map<str, str> = [:], timeout: float = 30.0) -> Response!
// Makes any kind of request. 'params' go after '?' in the address, 'retries' tries again when the site is busy or cannot be reached.
http.send(method: str, url: str, body: str = "", headers: Map<str, str> = [:], params: Map<str, str> = [:], form: Map<str, str> = [:], json: str = "", data: List<byte> = [], files: Map<str, File> = [:], timeout: float = 30.0, redirects: int = 10, retries: int = 0) -> Response!
// Downloads to a file without holding it all in memory, and gives its size. 'timeout' is for the whole download, 0 means no limit.
http.download(url: str, path: str, headers: Map<str, str> = [:], timeout: float = 0.0) -> int!
// Gives the lines of the response one by one as they arrive, for services that answer slowly piece by piece.
http.stream(url: str, each: fn(str), method: str = "GET", body: str = "", headers: Map<str, str> = [:], json: str = "", timeout: float = 300.0) -> Response!
// The header for a site that asks for a user name and password: http.get(url, http.basic_auth("ada", "secret"))
http.basic_auth(user: str, password: str) -> Map<str, str>
// A page as the answer of the server.
http.html(body: str, status: int = 200) -> Response
// Json as the answer of the server.
http.json(body: str, status: int = 200) -> Response
// Sends the browser to another address.
http.redirect(url: str) -> Response
// Bytes as the answer of the server: http.bytes(picture, "image/png")
http.bytes(data: List<byte>, kind: str = "application/octet-stream") -> Response
// Answers with a file from a folder: http.files("public", req.path). What is outside the folder is never sent.
http.files(dir: str, path: str) -> Response
// Makes text from users safe to show inside html.
http.escape(text: str) -> str
// Opens the port and calls 'handler' for each request. Requests are handled at the same time. With 'certificate' the pages are encrypted (https). It is the PEM text with the certificate followed by its private key, usually from a file: fs.read("site.pem")?
http.serve<R: Reply>(port: int, take handler: fn(Request) -> R, host: str = "127.0.0.1", certificate: str = "") -> void!
```

## `json`

Reads and writes json. If the form of the data is known, write a struct and use json.parse. 'Value' is for data whose form is not known.

```
// The target type is written: let user: User = json.parse(text)?
json.parse(text: str) -> T!
// Converts the value to json on one line.
json.stringify(value: T) -> str
// Converts the value to readable json.
json.pretty(value: T) -> str
// Turns anything into a json.Value, to mix types: let body = ["id": json.value(1), "name": json.value("Ada")]
json.value(value: T) -> json.Value
// Describes the form of a type as a json schema, with its /// lines: json.schema(User). In a function with <T> it can also be json.schema(T).
json.schema(type: T) -> json.Value
// Any json value. It is read and written like the other types: let v: json.Value = json.parse(text)?
enum json.Value
    // The value at a path of names and positions: v.get("users.0.name"). It is null if something on the way is missing.
    .get(self, path: str) -> Value
    // The text, or none if it is something else.
    .to_text(self) -> str?
    // The whole number, or none if it is something else.
    .to_int(self) -> int?
    // The number, or none if it is something else.
    .to_float(self) -> float?
    // The true or false, or none if it is something else.
    .to_bool(self) -> bool?
    // The items, empty if it is not a list.
    .to_list(self) -> List<Value>
    // The names and values, empty if it is not a map.
    .to_map(self) -> Map<str, Value>
    // Is it null, or was it missing?
    .is_null(self) -> bool
```

## `jwt`

Signed tokens that say who a user is (HS256).

```
// Makes a token from claims written as json. 'seconds' is how long it is valid: jwt.sign(json.stringify(["sub": "42"]), secret, seconds: 3600)
jwt.sign(claims: str, secret: str, seconds: int = 0) -> str!
// Checks the signature and the time, and gives the claims as json: let user: User = json.parse(jwt.verify(token, secret)?)?
jwt.verify(token: str, secret: str) -> str!
```

## `log`

Messages about what the program does, for those who run it. They go to the error output with the time and the level, so they do not mix with the results of the program.

```
// Details for finding a mistake. Only shown after log.level("debug").
log.debug(text: str)
// What happens normally.
log.info(text: str)
// Something unusual, the program goes on.
log.warn(text: str)
// Something failed.
log.error(text: str)
// The lowest level that is shown: "debug", "info", "warn", "error" or "off". The variable KOLAY_LOG sets it from outside.
log.level(name: str)
// Also writes the messages to the end of this file.
log.file(path: str) -> void!
// Writes every message as a line of json, for programs that collect them.
log.as_json(on: bool = true)
```

## `mail`

Sends email.

```
// The server that delivers the mail
struct mail.Server
    host: str
    user: str
    password: str
    port: int
// A mail to send. Several addresses are separated by commas.
struct mail.Mail
    to: str
    subject: str
    text: str = ""
    // The same with formatting. Programs that cannot show it use 'text'.
    html: str = ""
    // The sender, such as "Ada <ada@example.com>". Empty means the user of the server.
    from: str = ""
    cc: str = ""
    // These people get the mail, but the others do not see them.
    bcc: str = ""
    reply_to: str = ""
    // The paths of files to add.
    files: List<str> = []
// The server of your mail provider: mail.server("smtp.example.com", "ada@example.com", password). The connection is always encrypted when there is a password.
mail.server(host: str, user: str = "", password: str = "", port: int = 587) -> Server
// Sends a mail: mail.send(server, mail.Mail(to: "bob@example.com", subject: "Hello", text: "Hi Bob"))?
mail.send(server: Server, m: Mail) -> void!
```

## `math`

Roots, logarithms, angles and whole number tricks.

```
const math.pi
const math.e
const math.tau
const math.infinity
// Square root.
math.sqrt(x: float) -> float
// Cube root.
math.cbrt(x: float) -> float
// e to the power x.
math.exp(x: float) -> float
// Natural logarithm, or the logarithm in the given base: math.log(8.0, 2.0) is 3.
math.log(x: float, base: float? = none) -> float
// Sine. Angles are in radians: math.sin(math.radians(30.0)).
math.sin(x: float) -> float
// Cosine.
math.cos(x: float) -> float
// Tangent.
math.tan(x: float) -> float
// The angle whose sine is x.
math.asin(x: float) -> float
// The angle whose cosine is x.
math.acos(x: float) -> float
// The angle whose tangent is x.
math.atan(x: float) -> float
// The angle of the point (x, y).
math.atan2(y: float, x: float) -> float
// Hyperbolic sine.
math.sinh(x: float) -> float
// Hyperbolic cosine.
math.cosh(x: float) -> float
// Hyperbolic tangent.
math.tanh(x: float) -> float
// The length of the long side of a right triangle.
math.hypot(x: float, y: float) -> float
// Radians to degrees.
math.degrees(x: float) -> float
// Degrees to radians.
math.radians(x: float) -> float
// The smaller of two numbers.
math.min<T: Num>(a: T, b: T) -> T
// The larger of two numbers.
math.max<T: Num>(a: T, b: T) -> T
// Are they almost equal? Results such as 0.1 + 0.2 are compared with this instead of '=='.
math.is_close(a: float, b: float, tolerance: float = 0.000000001) -> bool
// The largest number that divides both.
math.gcd(a: int, b: int) -> int
// The smallest number that both divide.
math.lcm(a: int, b: int) -> int
// 5! = 1 * 2 * 3 * 4 * 5. The largest that fits is 20.
math.factorial(n: int) -> int
// In how many ways k items can be chosen from n.
math.choose(n: int, k: int) -> int
// Is it a prime number?
math.is_prime(n: int) -> bool
```

## `net`

Plain connections, for talking to programs that have no library of their own. For web pages use 'http', for live messages 'ws'.

```
// An open connection
struct net.Connection
    // Sends a text. Nothing is added to it, a line needs its own "\n".
    .send(self, text: str) -> void!
    // Sends bytes.
    .send_bytes(self, data: List<byte>) -> void!
    // Waits for the next line, none means that the other side has closed the connection.
    .read_line(self) -> str?!
    // Waits for the next bytes and gives at most this many. Empty means that the connection has ended.
    .read(self, most: int = 65536) -> List<byte>!
    // Waits for exactly this many bytes.
    .read_exact(self, size: int) -> List<byte>!
    // Reads until the other side closes the connection.
    .read_all(self) -> List<byte>!
    // How long reading may wait. 0 is without end.
    .timeout(self, seconds: float)
    // Encrypts the connection from here on and checks that the other side is 'host'. For protocols that agree on this after a few plain words, such as STARTTLS. If it fails the connection is closed. For 'trust' see 'connect'.
    .encrypt(self, host: str, trust: str = "") -> void!
    // Ends the connection. It also ends when nobody holds it any more.
    .close(self)
    // The address and port of the other side, such as "127.0.0.1:50312". No two open connections have the same.
    .address(self) -> str
    // The address of the other side without the port. Several connections from one computer have the same.
    .host(self) -> str
// Waits for others to connect
struct net.Listener
    // Waits for the next connection.
    .accept(self) -> Connection!
    // The port, useful if it was opened with 0.
    .port(self) -> int
// Sends and receives single packets (UDP)
struct net.Packets
    // Sends a packet. Nobody tells whether it arrives.
    .send(self, host: str, port: int, data: List<byte>) -> void!
    // Waits for a packet. With 'timeout' it fails if none comes in these seconds.
    .receive(self, timeout: float = 0.0) -> Packet!
    // The port, useful if it was opened with 0.
    .port(self) -> int
// A received packet and who sent it
struct net.Packet
    data: List<byte>
    host: str
    port: int
// Connects to a program on another computer. With 'tls' the connection is encrypted and the name of the other side is checked. 'trust' replaces the known certificates by the ones in this PEM text, for servers with a certificate of their own.
net.connect(host: str, port: int, tls: bool = false, timeout: float = 30.0, trust: str = "") -> Connection!
// Starts to wait for connections. Only this computer can connect, for all others write host: "0.0.0.0". With 'certificate' the connections are encrypted. It is the PEM text with the certificate followed by its private key, usually from a file: fs.read("site.pem")?
net.listen(port: int, host: str = "127.0.0.1", certificate: str = "") -> Listener!
// Connects to a program on this computer that waits at a file, such as "/var/run/docker.sock" (Linux and Mac).
net.connect_file(path: str) -> Connection!
// Waits at a file for programs on this computer. Who may connect is decided by the rights of the folder (Linux and Mac).
net.listen_file(path: str) -> Listener!
// Opens a port for packets, 0 takes a free one.
net.packets(port: int = 0, host: str = "127.0.0.1") -> Packets!
// The number addresses behind a name.
net.lookup(host: str) -> List<str>!
// Does something answer on this port?
net.is_open(host: str, port: int, timeout: float = 2.0) -> bool
```

## `path`

Works on the text of a path and never touches the disk.

```
// Joins the parts with the separator of the operating system: path.join("data", "a.txt").
path.join(a: str, b: str, c: str = "", d: str = "") -> str
// The last part: "a/b.txt" gives "b.txt".
path.name(path: str) -> str
// The last part without the extension: "a/b.txt" gives "b".
path.stem(path: str) -> str
// The extension without the dot: "a/b.txt" gives "txt". Empty if there is none.
path.extension(path: str) -> str
// The folder it is in: "a/b.txt" gives "a".
path.parent(path: str) -> str
// The same path with another extension: path.with_extension("a.txt", "md") gives "a.md".
path.with_extension(path: str, extension: str) -> str
// The parts between the separators.
path.parts(path: str) -> List<str>
// Does it start from the root of the disk?
path.is_absolute(path: str) -> bool
// Resolves the '.' and '..' in it.
path.normalize(path: str) -> str
// The way from one folder to a path: path.relative("a/b/c.txt", from: "a") gives "b/c.txt".
path.relative(path: str, from: str) -> str
```

## `process`

Runs other programs.

```
// What a finished program left behind
struct process.Output
    text: str
    errors: str
    code: int
    .is_ok(self) -> bool
// Runs a program and returns what it printed. Fails if the program fails.
process.run(name: str, args: List<str> = [], input: str = "", dir: str = "", timeout: float = 0.0) -> str!
// Runs a program and returns its text, errors and code. Fails only if it cannot be started or runs out of time.
process.output(name: str, args: List<str> = [], input: str = "", dir: str = "", timeout: float = 0.0) -> Output!
// Runs a program on the screen, it can also ask questions. Fails if the program fails.
process.show(name: str, args: List<str> = [], dir: str = "") -> void!
// Ends this program with the given code. 0 means success.
process.exit(code: int = 0)
```

## `random`

For games and experiments. For passwords and keys use 'crypto'.

```
// A random integer, both ends included.
random.int(from: int, to: int) -> int
// A random number between 0 and 1, or between two numbers.
random.float(from: float = 0.0, to: float = 1.0) -> float
// True with the given chance: random.bool(0.1) is true one time out of ten.
random.bool(chance: float = 0.5) -> bool
// One item of the list, or none if it is empty.
random.choice<T>(list: List<T>) -> T?
// Different items of the list in random order.
random.sample<T>(list: List<T>, count: int) -> List<T>
// One item, where items with a larger weight come more often: random.weighted(["rare", "common"], [1.0, 9.0]).
random.weighted<T>(list: List<T>, weights: List<float>) -> T?
// Mixes the list itself.
random.shuffle<T>(mut list: List<T>)
// A number around 'mean' that follows the bell curve.
random.normal(mean: float = 0.0, deviation: float = 1.0) -> float
// After the same seed the same numbers come. Used to repeat an experiment.
random.seed(n: int)
```

## `re`

Regular expressions. Write patterns as r"..." so that '\' and '{' stay as they are.

```
// One match in a text
struct re.Match
    text: str
    // The position of the first character, and the position after the last one
    start: int
    end: int
    // What each (...) matched, in order. Empty if it took no part.
    groups: List<str>
    // What each (?<name>...) matched.
    names: Map<str, str>
// The first match, or none: re.find(r"\d+", "room 42")?.text is "42".
re.find(pattern: str, text: str) -> Match?
// All matches, from left to right.
re.find_all(pattern: str, text: str) -> List<Match>
// Does the pattern appear in the text? Put ^ and $ around the pattern to check the whole text.
re.matches(pattern: str, text: str) -> bool
// Replaces every match. In the new text $1 is the first (...) and $name a named one.
re.replace(pattern: str, text: str, with: str) -> str
// Replaces every match with what the function gives: re.replace_with(r"\d+", text, m => "<{m.text}>")
re.replace_with(pattern: str, text: str, f: fn(Match) -> str) -> str
// Splits the text at every match.
re.split(pattern: str, text: str) -> List<str>
// Makes a text safe to put into a pattern, so that its characters have no special meaning.
re.escape(text: str) -> str
// Is this a valid pattern? For patterns that come from outside. The other functions stop the program if it is not.
re.check(pattern: str) -> void!
```

## `sql`

Queries for packages that talk to a database. For a database in a file there is 'sqlite', which needs none of this.

```
// A query whose values are kept apart from its text, so that they cannot change its meaning. A text written where a Query is expected becomes one, with everything in {} as a value: let q: sql.Query = "select * from users where age >= {limit}" A text that was made elsewhere is refused. For the rare cases where that is needed, write sql.Query(texts: [text], values: []).
struct sql.Query
    // The text around the values, always one more than there are values
    texts: List<str>
    // The values as json. Bytes are written as "x48656c6c6f".
    values: List<str>
```

## `sqlite`

A database in one file, without a server. The values in {} of a query are never mixed into the query text, so they cannot change its meaning: let adults: List<User> = db.query("select * from users where age >= {limit}")?

```
// An open database
struct sqlite.Db
    // Runs a command and gives the number of changed rows: db.run("delete from users where id = {id}")?
    .run(self, sql: str) -> int!
    // The rows of a query. A struct is filled by the names of the columns, a tuple by their order, and a single column gives its value.
    .query(self, sql: str) -> List<Map<str, json.Value>>!
    // The first row: let user: User = db.one("select * from users where id = {id}")? With T? it is none if there is no row, otherwise that is an error.
    .one(self, sql: str) -> Map<str, json.Value>!
    // Like 'query' for a text made elsewhere. Never put values from outside into it.
    .raw(self, sql: str) -> List<Map<str, json.Value>>!
    // Adds a struct or a map as a row and gives the row's number. Fields that are none are left to the database.
    .insert<T>(self, table: str, row: T) -> int!
    // Starts a group of changes that count together. They are much faster this way.
    .begin(self) -> void!
    // Keeps the changes since 'begin'.
    .commit(self) -> void!
    // Forgets the changes since 'begin'.
    .rollback(self) -> void!
    // Runs several commands separated by ';', such as those that prepare the tables.
    .script(self, sql: str) -> void!
    // The names of the tables.
    .tables(self) -> List<str>!
// Opens the database in this file and makes it if it is missing. ":memory:" keeps it only while the program runs.
sqlite.open(path: str) -> Db!
```

## `stats`

Numbers that describe a list of numbers. All of them take List<float>, for whole numbers write list.map(x => float(x)). An empty list stops the program.

```
// The average.
stats.mean(list: List<float>) -> float
// The value in the middle.
stats.median(list: List<float>) -> float
// The value that 'percent' of the numbers are not above. Between two numbers it takes a point in proportion.
stats.percentile(list: List<float>, percent: float) -> float
// The number that comes most often, the first one if several do.
stats.mode(list: List<float>) -> float
// How far the numbers are spread, squared. For all of a group instead of a sample of it, write whole: true.
stats.variance(list: List<float>, whole: bool = false) -> float
// How far the numbers usually are from the average.
stats.deviation(list: List<float>, whole: bool = false) -> float
// Do two lists rise and fall together? 1 is always, 0 is not related, -1 is the opposite.
stats.correlation(a: List<float>, b: List<float>) -> float
// The straight line closest to the points: let (slope, start) = stats.line(x, y)
stats.line(x: List<float>, y: List<float>) -> (float, float)
```

## `time`

Clocks and waiting. For calendar dates see 'date'.

```
// The current time in seconds since 1970.
time.now() -> float
// Waits this many seconds.
time.sleep(seconds: float)
// Seconds from a clock that never jumps. Used to measure how long something takes.
time.clock() -> float
// Runs the function and gives how many seconds it took.
time.measure(f: fn()) -> float
```

## `toml`

Reads and writes settings files into your own types.

```
// Reads a settings file: let settings: Settings = toml.parse(fs.read("app.toml")?)?
toml.parse(text: str) -> T!
// Converts a struct or a map to toml.
toml.stringify(value: T) -> str
```

## `url`

Takes web addresses apart and puts them together.

```
// The parts of a web address
struct url.Url
    scheme: str
    host: str
    port: int? = none
    path: str = "/"
    // What comes after '?', already decoded
    query: Map<str, str> = [:]
    // What comes after '#'
    fragment: str = ""
    user: str = ""
    password: str = ""
    // The address as text.
    .to_text(self) -> str
// Takes an address apart: url.parse("https://example.com/a?q=1")?.host
url.parse(text: str) -> Url!
// The full address of a link found on a page: url.join("https://example.com/a/", "../b") is "https://example.com/b".
url.join(base: str, link: str) -> str!
// Makes a text safe to put into an address: "a b&c" becomes "a%20b%26c".
url.encode(text: str) -> str
// The opposite of encode.
url.decode(text: str) -> str!
// Writes a query: url.query(["q": "a b", "page": "2"]) is "q=a+b&page=2".
url.query(params: Map<str, str>) -> str
```

## `uuid`

Identifiers that are never the same twice.

```
// A random identifier such as "9b2c0f1e-6a4d-4c57-8f63-1d2e3f4a5b6c".
uuid.v4() -> str
// An identifier that starts with the time, so that newer ones sort after older ones. A good choice for databases.
uuid.v7() -> str
// Is this text an identifier in this form?
uuid.is_valid(text: str) -> bool
```

## `ws`

Connections that stay open and carry messages in both directions (WebSocket).

```
// An open connection. One task can wait for messages while another one sends.
struct ws.Socket
    // Sends a text.
    .send(self, text: str) -> void!
    // Sends bytes.
    .send_bytes(self, data: List<byte>) -> void!
    // Waits for the next message, none means that the connection was closed. With 'timeout' it fails if nothing comes in these seconds.
    .receive(self, timeout: float = 0.0) -> str?!
    // The same for messages that are not text.
    .receive_bytes(self, timeout: float = 0.0) -> List<byte>?!
    // Says goodbye and ends the connection.
    .close(self)
    // The path that was asked for, such as "/chat?room=1".
    .path(self) -> str
// Connects to a server: let chat = ws.connect("wss://example.com/chat")? 'trust' replaces the known certificates by the ones in this PEM text, for servers with a certificate of their own.
ws.connect(address: str, headers: Map<str, str> = [:], timeout: float = 30.0, trust: str = "") -> Socket!
// Waits for connections and runs the function for each of them at the same time. Pages of other sites are refused, unless they are named in 'allow': allow: ["example.com"]. With 'certificate' the connections are encrypted (wss). It is the PEM text with the certificate followed by its private key.
ws.serve(port: int, take handler: fn(Socket), host: str = "127.0.0.1", allow: List<str> = [], certificate: str = "") -> void!
```

## `xml`

Reads xml such as feeds, maps and office files. Elements are the same as in 'html': select, first, text, attr and the others. A name with a prefix is written "media|title".

```
// Reads xml: for item in xml.parse(text)?.select("channel > item") { print(item.first("title")?.text()) }
xml.parse(text: str) -> html.Element!
// Makes a text safe to put between tags or into an attribute.
xml.escape(text: str) -> str
```

## `yaml`

Reads and writes yaml, such as the settings of Docker and GitHub Actions.

```
// Reads yaml: let settings: Settings = yaml.parse(text)?
yaml.parse(text: str) -> T!
// Converts the value to yaml.
yaml.stringify(value: T) -> str
```

## `zip`

Archives that hold files and folders.

```
// A file in an archive
struct zip.Entry
    name: str
    size: int
    compressed: int
    is_dir: bool
// Makes an archive from files and folders: zip.create("photos.zip", ["photos", "notes.txt"])
zip.create(path: str, items: List<str>) -> void!
// What is in the archive.
zip.list(path: str) -> List<Entry>!
// Opens the archive into a folder. A file that would land outside the folder is refused.
zip.extract(path: str, to: str) -> int!
// The bytes of one file in the archive.
zip.read(path: str, name: str) -> List<byte>!
```
