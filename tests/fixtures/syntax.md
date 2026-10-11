# Syntax

AutoIt, whose keywords fold case and whose quotes double:

```au3
#include <Array.au3>
; a comment
Func Greet($sName)
    Local $iCount = 0x1F
    MsgBox(0, "He said ""hi""", $sName & @CRLF)
EndFunc
```

C, with a directive and a block comment:

```c
#include <stdio.h>
/* a block
   comment */
int main(void) {
    printf("%d\n", 42uL);
    return 0;
}
```

C++, with a raw string holding a quote:

```cpp
auto raw = R"json({"a": ")json";
constexpr long big = 1'000'000;
class Thing final {};
```

C#, where a verbatim string takes no escapes:

```cs
#region Setup
var path = @"C:\temp\x";
var hello = $"hi {name}";
int @class = 3;
```

Python, with a decorator and a docstring:

```python
@functools.cache
def area(r: float = 1.0) -> float:
    """Area of a circle."""
    return 3.14159 * r**2  # close enough
```

Markdown, with a fence inside it:

````markdown
# A heading

- a bullet with `code` and a [link](x.md)
- [ ] a task

```c
int x = 1;
```

> quoted *text* and $x+1$
````

A fence naming a language emi does not know keeps the plain look:

```rust
fn main() {}
```

Rust, where a lifetime shares the character literal's quote:

```rust
#[derive(Debug)]
struct Note<'a> {
    text: &'a str,
}

fn main() {
    let raw = r#"a " inside"#;
    println!("{raw} {}", 'x');
}
```

Shell, where `#` is only a comment at the start of a word:

```sh
set -eu
for f in "$@"; do
    echo "${#f} bytes in '$f'"   # a count
done
```

JSON, which has no comments at all:

```json
{
  "name": "emi",
  "ok": true,
  "sizes": [1, -2.5e3, null]
}
```

TOML, whose literal strings keep their backslashes:

```toml
# the package
[package]
name = "emi"
edition = 2024

[[bin]]
path = 'src\main.rs'
```

YAML, which is keys all the way down:

```yaml
name: tests
on:
  push:
    branches: [main]
jobs:
  build:
    steps:
      - uses: actions/checkout@v4
      - run: make test   # the gate
```
