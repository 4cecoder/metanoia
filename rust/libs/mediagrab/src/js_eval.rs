//! Pluggable JS evaluation interface + pure-Rust mini-JS evaluator for
//! YouTube signature decipher and `n`-parameter transform functions.

use std::collections::HashMap;

use crate::error::{GrabError, Result};

/// Interface for evaluating extracted YouTube player JavaScript functions.
///
/// Implementors can back this with `boa_engine` or another JS runtime;
/// [`MiniJsEvaluator`] provides a zero-dependency pure-Rust implementation
/// covering standard yt-dlp signature cipher and `n`-transform idioms.
pub trait JsEvaluator: Send + Sync {
    /// Evaluate a signature decipher script defining `func_name(s)` on `input`.
    fn eval_sig(&self, script: &str, func_name: &str, input: &str) -> Result<String>;

    /// Evaluate an `n`-parameter transform script defining `func_name(n)` on `input`.
    fn eval_n(&self, script: &str, func_name: &str, input: &str) -> Result<String>;
}

/// Pure-Rust subset JavaScript evaluator for extracted YouTube cipher and `n` functions.
#[derive(Debug, Default, Clone, Copy)]
pub struct MiniJsEvaluator;

impl JsEvaluator for MiniJsEvaluator {
    fn eval_sig(&self, script: &str, func_name: &str, input: &str) -> Result<String> {
        eval_js_function(script, func_name, input)
    }

    fn eval_n(&self, script: &str, func_name: &str, input: &str) -> Result<String> {
        eval_js_function(script, func_name, input)
    }
}

#[derive(Debug, Clone)]
enum JsVal {
    Str(String),
    Num(i64),
    Arr(Vec<JsVal>),
    Obj(HashMap<String, JsFunc>),
    Undefined,
}

#[derive(Debug, Clone)]
struct JsFunc {
    params: Vec<String>,
    body: String,
}

/// Evaluate a JS snippet defining helper objects/functions and invoke `func_name(input)`.
fn eval_js_function(script: &str, func_name: &str, input: &str) -> Result<String> {
    let mut env: HashMap<String, JsVal> = HashMap::new();
    let mut funcs: HashMap<String, JsFunc> = HashMap::new();

    // Parse top-level statements: `var NAME = { ... };` and `var NAME = function(...) { ... };`
    // and `function NAME(...) { ... }`.
    parse_top_level(script, &mut env, &mut funcs)?;

    let target = funcs.get(func_name).cloned().ok_or_else(|| {
        GrabError::PlayerChanged(format!("JS function '{func_name}' not found in script"))
    })?;

    let mut local_env = env;
    if let Some(param) = target.params.first() {
        local_env.insert(param.clone(), JsVal::Str(input.to_string()));
    }

    let ret = exec_block(&target.body, &mut local_env, &funcs)?;
    match ret {
        JsVal::Str(s) => Ok(s),
        JsVal::Arr(items) => {
            let mut out = String::new();
            for item in items {
                match item {
                    JsVal::Str(s) => out.push_str(&s),
                    JsVal::Num(n) => out.push_str(&n.to_string()),
                    _ => {}
                }
            }
            Ok(out)
        }
        other => Err(GrabError::PlayerChanged(format!(
            "JS function '{func_name}' returned non-string value: {other:?}"
        ))),
    }
}

fn parse_top_level(
    script: &str,
    env: &mut HashMap<String, JsVal>,
    funcs: &mut HashMap<String, JsFunc>,
) -> Result<()> {
    let bytes = script.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        skip_ws_and_semis(bytes, &mut i);
        if i >= bytes.len() {
            break;
        }

        if starts_with_keyword(script, i, "var")
            || starts_with_keyword(script, i, "let")
            || starts_with_keyword(script, i, "const")
        {
            let kw_len = if starts_with_keyword(script, i, "const") {
                5
            } else {
                3
            };
            i += kw_len;
            skip_ws(bytes, &mut i);
            let name = read_ident(script, &mut i);
            skip_ws(bytes, &mut i);
            if i < bytes.len() && bytes[i] == b'=' {
                i += 1;
                skip_ws(bytes, &mut i);
                if starts_with_keyword(script, i, "function") {
                    let func = parse_function_expr(script, &mut i)?;
                    funcs.insert(name, func);
                } else if i < bytes.len() && bytes[i] == b'{' {
                    let obj = parse_object_literal(script, &mut i)?;
                    env.insert(name, JsVal::Obj(obj));
                } else {
                    skip_until_semi(bytes, &mut i);
                }
            } else {
                skip_until_semi(bytes, &mut i);
            }
        } else if starts_with_keyword(script, i, "function") {
            i += 8;
            skip_ws(bytes, &mut i);
            let name = read_ident(script, &mut i);
            let func = parse_function_params_and_body(script, &mut i)?;
            funcs.insert(name, func);
        } else {
            // Assignment like `NAME = function(...) { ... }`
            let name = read_ident(script, &mut i);
            skip_ws(bytes, &mut i);
            if !name.is_empty() && i < bytes.len() && bytes[i] == b'=' {
                i += 1;
                skip_ws(bytes, &mut i);
                if starts_with_keyword(script, i, "function") {
                    let func = parse_function_expr(script, &mut i)?;
                    funcs.insert(name, func);
                } else if i < bytes.len() && bytes[i] == b'{' {
                    let obj = parse_object_literal(script, &mut i)?;
                    env.insert(name, JsVal::Obj(obj));
                } else {
                    skip_until_semi(bytes, &mut i);
                }
            } else {
                skip_until_semi(bytes, &mut i);
            }
        }
    }

    Ok(())
}

fn parse_function_expr(script: &str, i: &mut usize) -> Result<JsFunc> {
    let bytes = script.as_bytes();
    if !starts_with_keyword(script, *i, "function") {
        return Err(GrabError::PlayerChanged("expected 'function'".to_string()));
    }
    *i += 8;
    skip_ws(bytes, i);
    // Optional function name
    if *i < bytes.len() && is_ident_start(bytes[*i]) {
        let _ = read_ident(script, i);
    }
    parse_function_params_and_body(script, i)
}

fn parse_function_params_and_body(script: &str, i: &mut usize) -> Result<JsFunc> {
    let bytes = script.as_bytes();
    skip_ws(bytes, i);
    if *i >= bytes.len() || bytes[*i] != b'(' {
        return Err(GrabError::PlayerChanged(
            "expected '(' in function".to_string(),
        ));
    }
    *i += 1;
    let params_start = *i;
    while *i < bytes.len() && bytes[*i] != b')' {
        *i += 1;
    }
    let params_str = &script[params_start..*i];
    if *i < bytes.len() {
        *i += 1;
    }
    let params: Vec<String> = params_str
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();

    skip_ws(bytes, i);
    let body = read_balanced_braces(script, i)?;
    Ok(JsFunc { params, body })
}

fn parse_object_literal(script: &str, i: &mut usize) -> Result<HashMap<String, JsFunc>> {
    let body = read_balanced_braces(script, i)?;
    let mut map = HashMap::new();
    let bytes = body.as_bytes();
    let mut pos = 0;

    while pos < bytes.len() {
        skip_ws(bytes, &mut pos);
        if pos >= bytes.len() {
            break;
        }
        if bytes[pos] == b',' {
            pos += 1;
            continue;
        }
        let key = if bytes[pos] == b'"' || bytes[pos] == b'\'' {
            read_string_lit(&body, &mut pos)
        } else {
            read_ident(&body, &mut pos)
        };
        skip_ws(bytes, &mut pos);
        if pos < bytes.len() && bytes[pos] == b':' {
            pos += 1;
            skip_ws(bytes, &mut pos);
            let func = parse_function_expr(&body, &mut pos)?;
            map.insert(key, func);
        } else {
            break;
        }
    }
    Ok(map)
}

fn exec_block(
    body: &str,
    env: &mut HashMap<String, JsVal>,
    funcs: &HashMap<String, JsFunc>,
) -> Result<JsVal> {
    let stmts = split_statements(body);
    for raw in stmts {
        let stmt = raw.trim();
        if stmt.is_empty() {
            continue;
        }
        if let Some(rest) = strip_keyword(stmt, "return") {
            return eval_expr(rest.trim(), env, funcs);
        }
        let stmt_clean = strip_keyword(stmt, "var")
            .or_else(|| strip_keyword(stmt, "let"))
            .or_else(|| strip_keyword(stmt, "const"))
            .unwrap_or(stmt)
            .trim();

        // Check for assignment `lhs = rhs` (not `==`).
        if let Some((lhs, rhs)) = split_assignment(stmt_clean) {
            let val = eval_expr(rhs.trim(), env, funcs)?;
            assign_lhs(lhs.trim(), val, env, funcs)?;
        } else {
            let _ = eval_expr(stmt_clean, env, funcs)?;
        }
    }
    Ok(JsVal::Undefined)
}

fn assign_lhs(
    lhs: &str,
    val: JsVal,
    env: &mut HashMap<String, JsVal>,
    funcs: &HashMap<String, JsFunc>,
) -> Result<()> {
    if let Some(bracket_pos) = lhs.find('[') {
        if lhs.ends_with(']') {
            let arr_name = lhs[..bracket_pos].trim();
            let idx_expr = &lhs[bracket_pos + 1..lhs.len() - 1];
            let idx = eval_num(idx_expr, env, funcs)?;
            if let Some(JsVal::Arr(arr)) = env.get_mut(arr_name) {
                let len = arr.len() as i64;
                if len > 0 {
                    let norm = idx.rem_euclid(len) as usize;
                    arr[norm] = val;
                    return Ok(());
                }
            }
            return Err(GrabError::PlayerChanged(format!(
                "cannot index non-array '{arr_name}'"
            )));
        }
    }
    env.insert(lhs.to_string(), val);
    Ok(())
}

fn eval_expr(
    expr: &str,
    env: &mut HashMap<String, JsVal>,
    funcs: &HashMap<String, JsFunc>,
) -> Result<JsVal> {
    let s = expr.trim();
    if s.is_empty() {
        return Ok(JsVal::Undefined);
    }

    // String literal
    if ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
        && s.len() >= 2
        && is_single_string_literal(s)
    {
        return Ok(JsVal::Str(s[1..s.len() - 1].to_string()));
    }

    // Integer literal
    if let Ok(n) = s.parse::<i64>() {
        return Ok(JsVal::Num(n));
    }

    // Array literal `[...]`
    if s.starts_with('[') && s.ends_with(']') {
        let inner = s[1..s.len() - 1].trim();
        let mut items = Vec::new();
        if !inner.is_empty() {
            for arg in split_args(inner) {
                items.push(eval_expr(arg.trim(), env, funcs)?);
            }
        }
        return Ok(JsVal::Arr(items));
    }

    // Binary `%`, `+`, `-` at top level (outside parens/brackets/quotes)
    if let Some((left, op, right)) = split_binary_op(s) {
        let lval = eval_expr(left, env, funcs)?;
        let rval = eval_expr(right, env, funcs)?;
        return match (lval, op, rval) {
            (JsVal::Num(a), '%', JsVal::Num(b)) if b != 0 => Ok(JsVal::Num(a % b)),
            (JsVal::Num(a), '+', JsVal::Num(b)) => Ok(JsVal::Num(a.wrapping_add(b))),
            (JsVal::Num(a), '-', JsVal::Num(b)) => Ok(JsVal::Num(a.wrapping_sub(b))),
            (JsVal::Str(a), '+', JsVal::Str(b)) => Ok(JsVal::Str(format!("{a}{b}"))),
            (JsVal::Str(a), '+', JsVal::Num(b)) => Ok(JsVal::Str(format!("{a}{b}"))),
            _ => Err(GrabError::PlayerChanged(format!(
                "unsupported binary op '{op}' in expression: {s}"
            ))),
        };
    }

    // Method call or function call: `target.method(args)` or `target["method"](args)` or `fn(args)`
    if s.ends_with(')') {
        if let Some(open_paren) = find_matching_open_paren(s) {
            let callee = s[..open_paren].trim();
            let args_str = &s[open_paren + 1..s.len() - 1];
            return eval_call(callee, args_str, env, funcs);
        }
    }

    // Property `.length`
    if let Some(base) = s.strip_suffix(".length") {
        let val = eval_expr(base.trim(), env, funcs)?;
        return match val {
            JsVal::Arr(a) => Ok(JsVal::Num(a.len() as i64)),
            JsVal::Str(st) => Ok(JsVal::Num(st.chars().count() as i64)),
            _ => Err(GrabError::PlayerChanged(format!(
                "cannot read .length of {base}"
            ))),
        };
    }

    // Index access `arr[idx]`
    if s.ends_with(']') {
        if let Some(open_br) = find_matching_open_bracket(s) {
            let base = s[..open_br].trim();
            let idx_expr = &s[open_br + 1..s.len() - 1];
            let idx = eval_num(idx_expr, env, funcs)?;
            let val = eval_expr(base, env, funcs)?;
            return match val {
                JsVal::Arr(a) if !a.is_empty() => {
                    let norm = idx.rem_euclid(a.len() as i64) as usize;
                    Ok(a[norm].clone())
                }
                JsVal::Str(st) => {
                    let chars: Vec<char> = st.chars().collect();
                    if chars.is_empty() {
                        Ok(JsVal::Undefined)
                    } else {
                        let norm = idx.rem_euclid(chars.len() as i64) as usize;
                        Ok(JsVal::Str(chars[norm].to_string()))
                    }
                }
                _ => Ok(JsVal::Undefined),
            };
        }
    }

    // Variable lookup
    if let Some(v) = env.get(s) {
        return Ok(v.clone());
    }

    Err(GrabError::PlayerChanged(format!(
        "unsupported JS expression: {s}"
    )))
}

fn eval_call(
    callee: &str,
    args_str: &str,
    env: &mut HashMap<String, JsVal>,
    funcs: &HashMap<String, JsFunc>,
) -> Result<JsVal> {
    let raw_args: Vec<&str> = split_args(args_str);

    // Check `obj["prop"]` or `obj.prop`
    if let Some((obj_name, method)) = split_member_access(callee) {
        // 1. Helper object method call: `obj.method(a, b)` where `a` may be mutated in place (JS array ref semantics)
        if let Some(JsVal::Obj(methods)) = env.get(obj_name).cloned() {
            if let Some(func) = methods.get(&method) {
                let first_arg_ident = raw_args
                    .first()
                    .map(|a| a.trim())
                    .filter(|a| env.contains_key(*a))
                    .map(ToString::to_string);

                let mut arg_vals = Vec::with_capacity(raw_args.len());
                for a in &raw_args {
                    arg_vals.push(eval_expr(a, env, funcs)?);
                }

                let mut sub_env = env.clone();
                for (p, v) in func.params.iter().zip(arg_vals) {
                    sub_env.insert(p.clone(), v);
                }
                let res = exec_block(&func.body, &mut sub_env, funcs)?;
                // Propagate in-place mutations to the first array argument (JS pass-by-reference for arrays).
                if let (Some(orig_name), Some(first_param)) = (first_arg_ident, func.params.first())
                {
                    if let Some(updated @ JsVal::Arr(_)) = sub_env.get(first_param) {
                        env.insert(orig_name, updated.clone());
                    }
                }
                return Ok(res);
            }
        }

        // 2. Built-in String / Array methods
        let mut arg_vals = Vec::with_capacity(raw_args.len());
        for a in &raw_args {
            arg_vals.push(eval_expr(a, env, funcs)?);
        }

        // Handle mutating array methods on named variable in `env`
        if let Some(JsVal::Arr(arr)) = env.get_mut(obj_name) {
            match method.as_str() {
                "reverse" => {
                    arr.reverse();
                    return Ok(JsVal::Arr(arr.clone()));
                }
                "splice" => {
                    let start = arg_as_i64(&arg_vals, 0).unwrap_or(0);
                    let len = arr.len() as i64;
                    let start_idx = if start < 0 {
                        (len + start).max(0) as usize
                    } else {
                        (start as usize).min(arr.len())
                    };
                    let delete_count = arg_as_i64(&arg_vals, 1)
                        .map(|n| n.max(0) as usize)
                        .unwrap_or(arr.len().saturating_sub(start_idx));
                    let end_idx = (start_idx + delete_count).min(arr.len());
                    let removed: Vec<JsVal> = arr.drain(start_idx..end_idx).collect();
                    if arg_vals.len() > 2 {
                        for (offset, item) in arg_vals.iter().skip(2).enumerate() {
                            arr.insert(start_idx + offset, item.clone());
                        }
                    }
                    return Ok(JsVal::Arr(removed));
                }
                "push" => {
                    for item in arg_vals {
                        arr.push(item);
                    }
                    return Ok(JsVal::Num(arr.len() as i64));
                }
                "pop" => {
                    return Ok(arr.pop().unwrap_or(JsVal::Undefined));
                }
                "shift" => {
                    return Ok(if arr.is_empty() {
                        JsVal::Undefined
                    } else {
                        arr.remove(0)
                    });
                }
                "unshift" => {
                    for (idx, item) in arg_vals.into_iter().enumerate() {
                        arr.insert(idx, item);
                    }
                    return Ok(JsVal::Num(arr.len() as i64));
                }
                _ => {}
            }
        }

        // Non-mutating methods on evaluated target
        let target_val = eval_expr(obj_name, env, funcs)?;
        return match (target_val, method.as_str()) {
            (JsVal::Str(s), "split") => {
                let sep = match arg_vals.first() {
                    Some(JsVal::Str(sep)) => sep.as_str(),
                    _ => "",
                };
                let parts: Vec<JsVal> = if sep.is_empty() {
                    s.chars().map(|c| JsVal::Str(c.to_string())).collect()
                } else {
                    s.split(sep).map(|p| JsVal::Str(p.to_string())).collect()
                };
                Ok(JsVal::Arr(parts))
            }
            (JsVal::Arr(arr), "join") => {
                let sep = match arg_vals.first() {
                    Some(JsVal::Str(sep)) => sep.as_str(),
                    _ => ",",
                };
                let parts: Vec<String> = arr
                    .into_iter()
                    .map(|v| match v {
                        JsVal::Str(s) => s,
                        JsVal::Num(n) => n.to_string(),
                        _ => String::new(),
                    })
                    .collect();
                Ok(JsVal::Str(parts.join(sep)))
            }
            (JsVal::Arr(arr), "slice") => {
                let len = arr.len() as i64;
                let start = normalize_slice_idx(arg_as_i64(&arg_vals, 0).unwrap_or(0), len);
                let end = normalize_slice_idx(arg_as_i64(&arg_vals, 1).unwrap_or(len), len);
                if start >= end {
                    Ok(JsVal::Arr(Vec::new()))
                } else {
                    Ok(JsVal::Arr(arr[start..end].to_vec()))
                }
            }
            (JsVal::Str(s), "slice") => {
                let chars: Vec<char> = s.chars().collect();
                let len = chars.len() as i64;
                let start = normalize_slice_idx(arg_as_i64(&arg_vals, 0).unwrap_or(0), len);
                let end = normalize_slice_idx(arg_as_i64(&arg_vals, 1).unwrap_or(len), len);
                if start >= end {
                    Ok(JsVal::Str(String::new()))
                } else {
                    Ok(JsVal::Str(chars[start..end].iter().collect()))
                }
            }
            (JsVal::Arr(mut arr), "reverse") => {
                arr.reverse();
                Ok(JsVal::Arr(arr))
            }
            _ => Err(GrabError::PlayerChanged(format!(
                "unsupported JS method call: {callee}({args_str})"
            ))),
        };
    }

    // Direct function call `foo(args)`
    if let Some(func) = funcs.get(callee) {
        let mut arg_vals = Vec::with_capacity(raw_args.len());
        for a in &raw_args {
            arg_vals.push(eval_expr(a, env, funcs)?);
        }
        let mut sub_env = env.clone();
        for (p, v) in func.params.iter().zip(arg_vals) {
            sub_env.insert(p.clone(), v);
        }
        return exec_block(&func.body, &mut sub_env, funcs);
    }

    Err(GrabError::PlayerChanged(format!(
        "unknown JS function '{callee}'"
    )))
}

fn eval_num(
    expr: &str,
    env: &mut HashMap<String, JsVal>,
    funcs: &HashMap<String, JsFunc>,
) -> Result<i64> {
    match eval_expr(expr, env, funcs)? {
        JsVal::Num(n) => Ok(n),
        other => Err(GrabError::PlayerChanged(format!(
            "expected number for '{expr}', got {other:?}"
        ))),
    }
}

fn arg_as_i64(args: &[JsVal], idx: usize) -> Option<i64> {
    match args.get(idx) {
        Some(JsVal::Num(n)) => Some(*n),
        _ => None,
    }
}

fn normalize_slice_idx(idx: i64, len: i64) -> usize {
    if idx < 0 {
        (len + idx).max(0) as usize
    } else {
        idx.min(len) as usize
    }
}

fn skip_ws(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn skip_ws_and_semis(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && (bytes[*i].is_ascii_whitespace() || bytes[*i] == b';') {
        *i += 1;
    }
}

fn skip_until_semi(bytes: &[u8], i: &mut usize) {
    let mut depth = 0_i32;
    while *i < bytes.len() {
        match bytes[*i] {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => depth = (depth - 1).max(0),
            b';' if depth == 0 => {
                *i += 1;
                return;
            }
            _ => {}
        }
        *i += 1;
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn starts_with_keyword(s: &str, i: usize, kw: &str) -> bool {
    let rest = &s[i..];
    if !rest.starts_with(kw) {
        return false;
    }
    rest.as_bytes()
        .get(kw.len())
        .is_none_or(|b| !is_ident_cont(*b))
}

fn strip_keyword<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    if starts_with_keyword(s, 0, kw) {
        Some(&s[kw.len()..])
    } else {
        None
    }
}

fn read_ident(s: &str, i: &mut usize) -> String {
    let bytes = s.as_bytes();
    let start = *i;
    while *i < bytes.len() && is_ident_cont(bytes[*i]) {
        *i += 1;
    }
    s[start..*i].to_string()
}

fn read_string_lit(s: &str, i: &mut usize) -> String {
    let bytes = s.as_bytes();
    let quote = bytes[*i];
    *i += 1;
    let start = *i;
    while *i < bytes.len() && bytes[*i] != quote {
        if bytes[*i] == b'\\' && *i + 1 < bytes.len() {
            *i += 2;
        } else {
            *i += 1;
        }
    }
    let out = s[start..*i].to_string();
    if *i < bytes.len() {
        *i += 1;
    }
    out
}

fn read_balanced_braces(s: &str, i: &mut usize) -> Result<String> {
    let bytes = s.as_bytes();
    if *i >= bytes.len() || bytes[*i] != b'{' {
        return Err(GrabError::PlayerChanged("expected '{'".to_string()));
    }
    *i += 1;
    let start = *i;
    let mut depth = 1_i32;
    let mut in_quote: Option<u8> = None;

    while *i < bytes.len() && depth > 0 {
        let b = bytes[*i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                *i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
        }
        *i += 1;
    }
    if depth != 0 {
        return Err(GrabError::PlayerChanged(
            "unterminated '{' block".to_string(),
        ));
    }
    Ok(s[start..*i - 1].to_string())
}

fn split_statements(body: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut start = 0;
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b';' if depth == 0 => {
                    out.push(&body[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    if start < body.len() {
        out.push(&body[start..]);
    }
    out
}

fn split_args(args: &str) -> Vec<&str> {
    if args.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let bytes = args.as_bytes();
    let mut start = 0;
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b',' if depth == 0 => {
                    out.push(&args[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    out.push(&args[start..]);
    out
}

fn split_assignment(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b'=' if depth == 0 => {
                    let prev = if i > 0 { bytes[i - 1] } else { 0 };
                    let next = bytes.get(i + 1).copied().unwrap_or(0);
                    if prev != b'=' && prev != b'!' && prev != b'<' && prev != b'>' && next != b'='
                    {
                        return Some((&s[..i], &s[i + 1..]));
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn split_binary_op(s: &str) -> Option<(&str, char, &str)> {
    let bytes = s.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b'%' | b'+' | b'-' if depth == 0 && i > 0 => {
                    return Some((&s[..i], b as char, &s[i + 1..]));
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn find_matching_open_paren(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn find_matching_open_bracket(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b']' => depth += 1,
                b'[' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn split_member_access(callee: &str) -> Option<(&str, String)> {
    // Handle `obj["prop"]` or `obj['prop']`
    if callee.ends_with(']') {
        if let Some(open) = find_matching_open_bracket(callee) {
            let prop_raw = callee[open + 1..callee.len() - 1].trim();
            if (prop_raw.starts_with('"') && prop_raw.ends_with('"'))
                || (prop_raw.starts_with('\'') && prop_raw.ends_with('\''))
            {
                return Some((
                    callee[..open].trim(),
                    prop_raw[1..prop_raw.len() - 1].to_string(),
                ));
            }
        }
    }
    // Handle `obj.prop` (find last `.` at paren/bracket depth 0)
    let bytes = callee.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut last_dot = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b'.' if depth == 0 => last_dot = Some(idx),
                _ => {}
            }
        }
    }
    let dot = last_dot?;
    Some((callee[..dot].trim(), callee[dot + 1..].trim().to_string()))
}

fn is_single_string_literal(s: &str) -> bool {
    let bytes = s.as_bytes();
    let q = bytes[0];
    let mut i = 1;
    while i < bytes.len() - 1 {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == q {
            return false;
        }
        i += 1;
    }
    true
}
