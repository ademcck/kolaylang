# Changes

## 0.8.0

**Language**

- Types can contain themselves, such as trees and nested comments.
- A trait can be used as a type: `List<Shape>` holds different shapes.
- `Set`, and Map keys of `bool`, `byte`, tuples, structs and enums.
- Branches of `if` and `match` with several lines give the value of their last line.
- `?` and `fail` work in the short functions given to `map`, `filter` and the like.
- `if let x = a && x > 5 && let y = b`, `if let mut`, and the same with `while`.
- `list[1..3]`, `(0..10).step(2)`, `(0..10).reversed()`.
- A program that stops shows which functions led there.

**Libraries**

- Encrypted servers: `certificate:` for `http.serve`, `ws.serve` and `net.listen`.
- `trust:` for `net.connect` and `ws.connect`, for servers with a certificate of their own.
- Connections through a file on Linux and Mac: `net.listen_file`, `net.connect_file`.

**Tools**

- Ready downloads for Windows, Linux and Mac.
- `kolay licenses` shows the licenses of what Kolay is made with.
