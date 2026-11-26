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
fn val(src: &str) -> Value {
    exec(src).0.unwrap_or_else(|e| panic!("`{}` failed: {}", src, e))
}
fn out(src: &str) -> String {
    let (r, o) = exec(src);
    r.unwrap_or_else(|e| panic!("program failed: {}\n{}", e, src));
    o
}
fn err(src: &str) -> String {
    exec(src).0.expect_err("expected an error").msg
}

#[test]
fn floats_and_math() {
    assert_eq!(val("1.5 + 2.25"), Value::Float(3.75));
    assert_eq!(val("7 / 2"), Value::Int(3));
    assert_eq!(val("7.0 / 2"), Value::Float(3.5));
    assert_eq!(val("float(3) * 2"), Value::Float(6.0));
    assert_eq!(val("int(3.99)"), Value::Int(3));
    assert_eq!(val("sqrt(16)"), Value::Float(4.0));
    assert_eq!(val("floor(-2.5)"), Value::Float(-3.0));
    assert_eq!(val("ceil(2.1)"), Value::Float(3.0));
    assert_eq!(val("round(2.5)"), Value::Float(3.0));
    assert_eq!(val("pow(2, 10)"), Value::Int(1024));
    assert_eq!(val("1.0 < 2"), Value::Bool(true));
    let Value::Float(s) = val("sin(PI / 2)") else { panic!() };
    assert!((s - 1.0).abs() < 1e-9);
    let Value::Float(c) = val("cos(0.0)") else { panic!() };
    assert!((c - 1.0).abs() < 1e-9);
    assert_eq!(out("println(3.0, 1.5, 0.1 + 0.2 > 0.3)"), "3.0 1.5 true\n");
    // literals are correctly rounded (this used to give 0.30000000000000004)
    assert_eq!(val("0.3"), Value::Float(0.3));
    assert_eq!(val("float(\"2.675\")"), Value::Float(2.675));
    assert_eq!(val("123.456 * 1000 == 123456.0"), Value::Bool(true));
    assert_eq!(val("(0..3) == [0,1,2]"), Value::Bool(true));
}

#[test]
fn structs_and_impl() {
    let src = r#"
        struct Point { x: int, y: int }
        impl Point {
            fn new(x: int, y: int) -> Point { Point { x: x, y: y } }
            fn manhattan(self) -> int { abs(self.x) + abs(self.y) }
            fn shift(mut self, dx: int) { self.x += dx; }
        }
        let mut p = Point::new(3, -4);
        p.shift(10);
        println(p.manhattan(), p.x, p);
        p.y = 7;
        p.x -= 3;
        println(p);
    "#;
    assert_eq!(out(src), "17 13 Point { x: 13, y: -4 }\nPoint { x: 10, y: 7 }\n");
}

#[test]
fn struct_errors() {
    assert!(err("struct P { x: int } let p = P { x: 1 }; p.x = 2;").contains("immutable"));
    assert!(err("struct P { x: int } P { y: 1 }").contains("no field"));
    assert!(err("struct P { x: int, y: int } P { x: 1 }").contains("missing field"));
    assert!(err("struct P { x: int } P { x: \"s\" }").contains("mismatched"));
    assert!(err("struct P { x: int } let p = P { x: 1 }; p.z").contains("no field"));
    assert!(err("Nope { a: 1 }").contains("cannot find struct"));
}

#[test]
fn enums_and_match() {
    let src = r#"
        enum Shape { Circle(float), Rect(int, int), Dot }
        fn area(s) {
            match s {
                Shape::Circle(r) => 3.0 * r * r,
                Shape::Rect(w, h) => float(w * h),
                Shape::Dot => 0.0,
            }
        }
        println(area(Shape::Circle(2.0)), area(Shape::Rect(3, 4)), area(Shape::Dot));
        println(Shape::Rect(1, 2), Shape::Dot);
    "#;
    assert_eq!(out(src), "12.0 12.0 0.0\nShape::Rect(1, 2) Shape::Dot\n");
}

#[test]
fn match_patterns_guards_and_or() {
    let src = r#"
        fn classify(n: int) -> str {
            match n {
                0 => "zero",
                1 | 2 | 3 => "small",
                x if x < 0 => "negative",
                x if x % 2 == 0 => "even",
                _ => "odd",
            }
        }
        for n in [0, 2, -5, 8, 9] { println(classify(n)); }
        let word = match "b" { "a" => 1, "b" => 2, _ => 0 };
        println(word, match true { true => "yes", false => "no" });
    "#;
    assert_eq!(out(src), "zero\nsmall\nnegative\neven\nodd\n2 yes\n");
    assert!(err("match 5 { 1 => 0 }").contains("non-exhaustive"));
}

#[test]
fn option_result_and_try() {
    let src = r#"
        fn half(n: int) -> Option {
            if n % 2 == 0 { Some(n / 2) } else { None }
        }
        fn quarter(n: int) -> Option {
            let h = half(n)?;
            let q = half(h)?;
            Some(q)
        }
        fn parse_sum(a: str, b: str) -> Result {
            let x = parse_int(a)?;
            let y = parse_int(b)?;
            Ok(x + y)
        }
        println(quarter(20), quarter(6), quarter(7));
        println(parse_sum("2", "40"), parse_sum("2", "x"));
        match half(8) { Some(v) => println("got", v), None => println("none") }
        println(unwrap_or(half(3), -1), is_some(half(2)), is_none(half(2)), unwrap(parse_int("5")));
    "#;
    assert_eq!(out(src), "Some(5) None None\nOk(42) Err(\"invalid integer `x`\")\ngot 4\n-1 true false 5\n");
    assert!(err("unwrap(None)").contains("unwrap"));
    assert!(err("fn f() { let x = 5?; x } f()").contains("`?`"));
}

#[test]
fn closures_and_higher_order() {
    let src = r#"
        let k = 10;
        let add_k = |x| x + k;
        let nums = [1, 2, 3, 4, 5, 6];
        println(map(nums, add_k));
        println(filter(nums, |n| n % 2 == 0));
        println(fold(nums, 0, |acc, n| acc + n * n));
        println(any(nums, |n| n > 5), all(nums, |n| n > 1));
        println(sort_by(["ccc", "a", "bb"], |s| len(s)));
        fn double(x) { x * 2 }
        println(map(nums, double));
        let compose = |f, g| |x| f(g(x));
        let inc_then_double = compose(double, |x| x + 1);
        println(inc_then_double(5));
        println(nums.map(|n| n * 3).filter(|n| n > 6));
    "#;
    assert_eq!(
        out(src),
        "[11, 12, 13, 14, 15, 16]\n[2, 4, 6]\n91\ntrue false\n[\"a\", \"bb\", \"ccc\"]\n[2, 4, 6, 8, 10, 12]\n12\n[9, 12, 15, 18]\n"
    );
}

#[test]
fn closures_capture_by_value() {
    let src = r#"
        let mut n = 1;
        let f = |x| x + n;
        n = 100;
        println(f(1), n);
    "#;
    assert_eq!(out(src), "2 100\n");
}

#[test]
fn maps() {
    let src = r#"
        let mut m = {"a": 1, "b": 2};
        m["c"] = 3;
        m["a"] += 10;
        println(m, len(m), has(m, "b"), m["a"]);
        m.insert("d", 4);
        println(keys(m), values(m));
        println(get(m, "zz"), get(m, "zz", 0), get(m, "d"));
        println(m.remove("b"), m.remove("nope"), len(m));
        let mut count = {};
        for w in split("the cat the dog the end", " ") {
            count[w] = get(count, w, 0) + 1;
        }
        println(count["the"], count["cat"], items(count)[0]);
        for k in keys(count) { print(k, ""); }
        println();
    "#;
    assert_eq!(
        out(src),
        "{\"a\": 11, \"b\": 2, \"c\": 3} 3 true 11\n[\"a\", \"b\", \"c\", \"d\"] [11, 2, 3, 4]\nNone 0 Some(4)\nSome(2) None 3\n3 1 [\"the\", 3]\nthe cat dog end \n"
    );
    assert!(err("let m = {\"a\": 1}; m[\"zz\"]").contains("not found"));
    assert!(err("let m = {\"a\": 1}; m[\"a\"] = 2;").contains("immutable"));
}

#[test]
fn mutating_methods_in_place() {
    let src = r#"
        let mut xs = [3, 1, 2];
        xs.push(9);
        xs.sort();
        println(xs, xs.pop(), xs);
        xs.insert(1, 100);
        xs.reverse();
        println(xs, xs.remove(0), len(xs));
        xs.clear();
        println(xs, xs.pop());
        struct Bag { items: array }
        let mut b = Bag { items: [] };
        b.items.push(5);
        b.items.push(6);
        println(b.items, b);
    "#;
    assert_eq!(out(src), "[1, 2, 3, 9] Some(9) [1, 2, 3]\n[3, 2, 100, 1] 3 3\n[] None\n[5, 6] Bag { items: [5, 6] }\n");
    assert!(err("let xs = [1]; xs.push(2);").contains("immutable"));
}

#[test]
fn if_match_blocks_are_expressions() {
    let src = r#"
        let a = if 3 > 2 { "big" } else { "small" };
        let b = { let t = 4; t * t };
        let c = if false { 1 } else if true { 2 } else { 3 };
        fn sign(n) { if n < 0 { -1 } else if n == 0 { 0 } else { 1 } }
        println(a, b, c, sign(-9), sign(0), sign(4));
        let mut i = 0;
        loop { i += 1; if i == 5 { break; } }
        println(i);
        let mut total = 0;
        for n in 1..=4 { if n == 3 { continue; } total += n; }
        println(total);
    "#;
    assert_eq!(out(src), "big 16 2 -1 0 1\n5\n7\n");
}

#[test]
fn early_return_from_nested_control_flow() {
    let src = r#"
        fn find(xs, target) {
            for i in 0..len(xs) {
                if xs[i] == target { return Some(i); }
            }
            None
        }
        fn first_neg(xs) {
            for x in xs { match x { n if n < 0 => { return n; }, _ => {} } }
            0
        }
        println(find([5, 6, 7], 7), find([5], 1), first_neg([1, 2, -3, -4]), first_neg([1]));
    "#;
    assert_eq!(out(src), "Some(2) None -3 0\n");
}

#[test]
fn format_strings() {
    assert_eq!(val("format(\"{} + {} = {}\", 1, 2.5, \"x\")"), Value::Str("1 + 2.5 = x".into()));
    assert_eq!(val("format(\"{:.2}|{:.0}|{{}}\", 3.14159, 2.5)"), Value::Str("3.14|2|{}".into()));
    assert_eq!(val("format(\"{:.1}\", 7)"), Value::Str("7.0".into()));
    assert!(err("format(\"{} {}\", 1)").contains("more"));
}

#[test]
fn string_functions() {
    assert_eq!(val("starts_with(\"nexbitra\", \"nex\") && ends_with(\"nexbitra\", \"tra\")"), Value::Bool(true));
    assert_eq!(val("replace(\"a-b-c\", \"-\", \"+\")"), Value::Str("a+b+c".into()));
    assert_eq!(val("find(\"hello\", \"ll\")"), val("Some(2)"));
    assert_eq!(val("repeat(\"ab\", 3)"), Value::Str("ababab".into()));
    assert_eq!(val("join(chars(\"abc\"), \"-\")"), Value::Str("a-b-c".into()));
    assert_eq!(val("len(lines(\"a\\nb\\nc\"))"), Value::Int(3));
    assert_eq!(val("slice(\"hello\", 1, 4)"), Value::Str("ell".into()));
    assert_eq!(val("\"héllo\".upper()"), Value::Str("HÉLLO".into()));
    assert_eq!(val("\"abc\".reverse()"), Value::Str("cba".into()));
}

#[test]
fn type_checks() {
    assert!(err("fn f(x: float) -> float { x } f(\"a\")").contains("mismatched"));
    assert_eq!(val("fn f(x: float) -> float { x } f(2)"), Value::Float(2.0)); // int -> float coercion
    assert!(err("let x: int = 2.5;").contains("mismatched"));
    assert!(err("struct A { v: int } struct B { v: int } fn f(a: A) { a } f(B { v: 1 })").contains("mismatched"));
    assert_eq!(val("type_of(1.5)"), Value::Str("float".into()));
    assert_eq!(val("struct S { a: int } type_of(S { a: 1 })"), Value::Str("S".into()));
}

#[test]
fn safety_still_holds() {
    assert!(err("fn f(n) { f(n + 1) } f(0)").contains("recursion"));
    assert!(err("loop { }").contains("execution limit"));
    assert!(err("[1][3]").contains("out of bounds"));
    assert!(err("1 % 0").contains("divide by zero"));
    // deeply nested source must be rejected, not crash the host
    let deep = format!("{}1{}", "(".repeat(5000), ")".repeat(5000));
    assert!(err(&deep).contains("nested too deeply"));
    let deep_blocks = format!("{}1{}", "{".repeat(5000), "}".repeat(5000));
    assert!(err(&deep_blocks).contains("nested too deeply"));
    assert!(err("range(100000000)").contains("range"));
}

// ---------------------------------------------------------------- realistic programs

#[test]
fn program_expression_evaluator() {
    let src = r#"
        enum Expr { Num(float), Add(array), Mul(array), Neg(array), Var(str) }
        fn eval(e, env) {
            match e {
                Expr::Num(n) => Ok(n),
                Expr::Var(name) => match get(env, name) {
                    Some(v) => Ok(v),
                    None => Err(format("unbound variable {}", name)),
                },
                Expr::Neg(args) => { let v = eval(args[0], env)?; Ok(-v) },
                Expr::Add(args) => { let a = eval(args[0], env)?; let b = eval(args[1], env)?; Ok(a + b) },
                Expr::Mul(args) => { let a = eval(args[0], env)?; let b = eval(args[1], env)?; Ok(a * b) },
            }
        }
        let env = {"x": 3.0};
        let e = Expr::Add([Expr::Mul([Expr::Num(2.0), Expr::Var("x")]), Expr::Neg([Expr::Num(1.5)])]);
        println(eval(e, env));
        println(eval(Expr::Var("y"), env));
    "#;
    assert_eq!(out(src), "Ok(4.5)\nErr(\"unbound variable y\")\n");
}

#[test]
fn program_bank_state_machine() {
    let src = r#"
        enum Tx { Deposit(int), Withdraw(int), Close }
        struct Account { owner: str, balance: int, open: bool }
        impl Account {
            fn apply(mut self, tx) -> Result {
                if !self.open { return Err("account closed"); }
                match tx {
                    Tx::Deposit(n) => { self.balance += n; Ok(self.balance) },
                    Tx::Withdraw(n) => {
                        if n > self.balance { Err(format("insufficient funds: need {}, have {}", n, self.balance)) }
                        else { self.balance -= n; Ok(self.balance) }
                    },
                    Tx::Close => { self.open = false; Ok(0) },
                }
            }
        }
        let mut acc = Account { owner: "ana", balance: 100, open: true };
        println(acc.apply(Tx::Deposit(50)));
        println(acc.apply(Tx::Withdraw(500)));
        println(acc.apply(Tx::Withdraw(120)));
        println(acc.apply(Tx::Close));
        println(acc.apply(Tx::Deposit(1)));
        println(acc);
    "#;
    assert_eq!(
        out(src),
        "Ok(150)\nErr(\"insufficient funds: need 500, have 150\")\nOk(30)\nOk(0)\nErr(\"account closed\")\nAccount { owner: \"ana\", balance: 30, open: false }\n"
    );
}

#[test]
fn program_sieve_and_matrix() {
    let src = r#"
        fn primes(n) {
            let mut sieve = [];
            for i in 0..n + 1 { sieve.push(true); }
            let mut out = [];
            for i in 2..n + 1 {
                if sieve[i] {
                    out.push(i);
                    let mut j = i * i;
                    while j <= n { sieve[j] = false; j += i; }
                }
            }
            out
        }
        println(primes(50));
        let mut m = [[1, 2], [3, 4]];
        m[1][0] = 30;
        let t = [[m[0][0], m[1][0]], [m[0][1], m[1][1]]];
        println(m, t, sum(map(m, |row| sum(row))));
    "#;
    assert_eq!(out(src), "[2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47]\n[[1, 2], [30, 4]] [[1, 30], [2, 4]] 37\n");
}

#[test]
fn program_memoised_fib_with_map() {
    let src = r#"
        fn fib(n, mut memo) {
            if n < 2 { return n; }
            if has(memo, n) { return memo[n]; }
            let r = fib(n - 1, memo) + fib(n - 2, memo);
            memo[n] = r;
            r
        }
        println(fib(40, {}));
    "#;
    // (the memo map is copied per call, so this just checks recursion + map semantics stay correct)
    let mut h = Buf(String::new());
    let r = run(src, &mut h, Limits { fuel: 200_000_000, max_depth: 64 });
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.msg));
    assert_eq!(h.0, "102334155\n");
}
