use nexlang::{run, Host, Limits, Value};

struct Buf(String);
impl Host for Buf {
    fn write(&mut self, s: &str) {
        self.0.push_str(s);
    }
}

fn exec(src: &str) -> (Result<Value, nexlang::Error>, String) {
    let mut h = Buf(String::new());
    let r = run(src, &mut h, Limits::default());
    (r, h.0)
}

#[test]
fn arithmetic_and_precedence() {
    assert_eq!(exec("2 + 3 * 4 - (10 / 5)").0.unwrap(), Value::Int(12));
    assert_eq!(exec("-7 % 3").0.unwrap(), Value::Int(-1));
}

#[test]
fn functions_recursion_and_implicit_return() {
    let src = r#"
        fn fib(n: int) -> int { if n < 2 { return n; } fib(n - 1) + fib(n - 2) }
        fn main() { println("fib", fib(15)); }
    "#;
    let (r, out) = exec(src);
    r.unwrap();
    assert_eq!(out, "fib 610\n");
}

#[test]
fn immutability_is_enforced() {
    let (r, _) = exec("let x = 1; x = 2;");
    assert!(r.unwrap_err().msg.contains("immutable"));
    assert_eq!(exec("let mut x = 1; x += 41; x").0.unwrap(), Value::Int(42));
}

#[test]
fn arrays_loops_and_indexing() {
    let src = r#"
        let mut xs = [3, 1, 2];
        xs[0] = 10;
        xs = push(xs, 5);
        let mut sum = 0;
        for x in xs { sum += x; }
        for i in 0..3 { sum += i; }
        let mut n = 0;
        while true { n += 1; if n == 4 { break; } }
        sum + n
    "#;
    assert_eq!(exec(src).0.unwrap(), Value::Int(10 + 1 + 2 + 5 + 3 + 4));
}

#[test]
fn safety_errors() {
    assert!(exec("[1,2][5]").0.unwrap_err().msg.contains("out of bounds"));
    assert!(exec("1 / 0").0.unwrap_err().msg.contains("divide by zero"));
    assert!(exec("9223372036854775807 + 1").0.unwrap_err().msg.contains("overflow"));
    assert!(exec("\"a\" + 1").0.unwrap_err().msg.contains("unsupported"));
    assert!(exec("fn f(x: int) -> int { x } f(\"s\")").0.unwrap_err().msg.contains("mismatched"));
    assert!(exec("fn f(n: int) -> int { f(n) } f(1)").0.unwrap_err().msg.contains("recursion"));
    let mut h = Buf(String::new());
    let r = run("while true { }", &mut h, Limits { fuel: 10_000, max_depth: 8 });
    assert!(r.unwrap_err().msg.contains("execution limit"));
}

#[test]
fn strings() {
    assert_eq!(exec("\"Nex\" + \"Bitra\"").0.unwrap(), Value::Str("NexBitra".into()));
    assert_eq!(exec("len(\"héllo\")").0.unwrap(), Value::Int(5));
    assert_eq!(exec("str(42) + \"!\"").0.unwrap(), Value::Str("42!".into()));
}

#[test]
fn parse_errors_have_positions() {
    let e = exec("let x = ;").0.unwrap_err();
    assert_eq!((e.pos.line, e.pos.col), (1, 9));
}

#[test]
fn stdlib_builtins() {
    assert_eq!(exec("join(sort([3,1,2]), \",\")").0.unwrap(), Value::Str("1,2,3".into()));
    assert_eq!(exec("len(range(10))").0.unwrap(), Value::Int(10));
    assert_eq!(exec("upper(trim(\"  hi \"))").0.unwrap(), Value::Str("HI".into()));
    assert_eq!(exec("join(split(\"a-b-c\", \"-\"), \"+\")").0.unwrap(), Value::Str("a+b+c".into()));
    assert_eq!(exec("contains([1,2,3], 2) && contains(\"nex\", \"ex\")").0.unwrap(), Value::Bool(true));
    assert_eq!(exec("slice([1,2,3,4], 1, 3)").0.unwrap(), Value::Array(vec![Value::Int(2), Value::Int(3)]));
    assert_eq!(exec("chr(ord(\"A\") + 1)").0.unwrap(), Value::Str("B".into()));
    assert!(exec("slice([1], 0, 5)").0.unwrap_err().msg.contains("out of bounds"));
}

struct Ext;
impl Host for Ext {
    fn write(&mut self, _: &str) {}
    fn ext_call(&mut self, name: &str, args: &[Value]) -> Option<Result<Value, String>> {
        match name {
            "double" => Some(match args {
                [Value::Int(i)] => Ok(Value::Int(i * 2)),
                _ => Err("bad args".into()),
            }),
            "denied" => Some(Err("capability `x` not granted".into())),
            _ => None,
        }
    }
}

#[test]
fn host_extensions_and_capability_denial() {
    assert_eq!(run("double(21)", &mut Ext, Limits::default()).unwrap(), Value::Int(42));
    assert!(run("denied()", &mut Ext, Limits::default()).unwrap_err().msg.contains("not granted"));
    assert!(run("nope()", &mut Ext, Limits::default()).unwrap_err().msg.contains("cannot find function"));
}
