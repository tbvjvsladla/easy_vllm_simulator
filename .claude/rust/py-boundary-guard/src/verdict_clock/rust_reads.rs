//! Rust comparisons, match arms and option definitions. Shell scripts in Rust strings use the
//! same reader as tracked shell scripts.

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{BinOp, Expr, Pat};

use super::shell_reads;
use super::{
    date_literal, is_period_name, option_finding, policy_date_option, Bindings, Finding, RustClock,
    Time, DATE_COMPARISON, DATE_SWITCH,
};

fn last_name(path: &syn::Path) -> String {
    path.segments
        .last()
        .map_or_else(String::new, |part| part.ident.to_string())
}

fn literal(expr: &Expr) -> Option<String> {
    if let Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(text),
        ..
    }) = expr
    {
        Some(text.value())
    } else {
        None
    }
}

fn method_period(name: &str) -> bool {
    matches!(
        name,
        "days"
            | "weeks"
            | "months"
            | "years"
            | "add_days"
            | "add_weeks"
            | "add_months"
            | "add_years"
            | "checked_add_days"
            | "checked_sub_days"
            | "checked_add_months"
            | "checked_sub_months"
            | "try_days"
            | "try_weeks"
            | "num_days"
            | "num_weeks"
    )
}

fn rust_clock(name: &str, bindings: &Bindings) -> Option<RustClock> {
    match name {
        "Instant" => Some(RustClock::Instant),
        "SystemTime" => Some(RustClock::SystemTime),
        _ => bindings.get(name).and_then(|value| value.rust_clock),
    }
}

fn with_type(mut value: Time, ty: &syn::Type, bindings: &Bindings) -> Time {
    let ty = if let syn::Type::Reference(reference) = ty {
        &reference.elem
    } else {
        ty
    };
    if let syn::Type::Path(path) = ty {
        value.rust_clock = rust_clock(&last_name(&path.path), bindings).or(value.rust_clock);
    }
    value
}

fn year_argument(arg: &Expr) -> bool {
    matches!(arg, Expr::Lit(node) if matches!(&node.lit, syn::Lit::Int(n) if n.base10_digits().len() == 4))
}

fn elapsed_time(expr: &Expr, bindings: &Bindings, clock: Option<RustClock>) -> Time {
    let value = time(expr, bindings);
    let measurement = match clock.or(value.rust_clock) {
        Some(RustClock::Instant) => true,
        Some(RustClock::SystemTime) => value.is_calendar() && !value.fixed && !value.period,
        None => is_runtime_start(expr),
    };
    if measurement {
        value.elapsed()
    } else {
        Time {
            calendar: true,
            ..value
        }
    }
}

fn time(expr: &Expr, bindings: &Bindings) -> Time {
    match expr {
        Expr::Binary(binary) => {
            let left = time(&binary.left, bindings);
            let right = time(&binary.right, bindings);
            match binary.op {
                BinOp::Sub(_) if left.calendar && right.calendar => left.elapsed(),
                BinOp::Add(_) => left.add_offset(right),
                BinOp::Mul(_) | BinOp::Div(_) | BinOp::Rem(_) | BinOp::Shl(_) | BinOp::Shr(_) => {
                    left.scaled(right)
                }
                _ => left.merge(right),
            }
        }
        Expr::Path(path) => {
            let name = last_name(&path.path);
            let mut value = bindings.get(&name).copied().unwrap_or_default();
            value.period |= is_period_name(&name);
            if name == "UNIX_EPOCH" {
                value.rust_clock = Some(RustClock::SystemTime);
            }
            value
        }
        Expr::Lit(node) => match &node.lit {
            syn::Lit::Str(s) => Time::default().with_date_literal(&s.value()),
            syn::Lit::ByteStr(s) => std::str::from_utf8(&s.value()).map_or_else(
                |_| Time::default(),
                |s| Time::default().with_date_literal(s),
            ),
            syn::Lit::Int(n) => Time::default().with_date_literal(n.base10_digits()),
            _ => Time::default(),
        },
        Expr::Call(call) => {
            let mut value = call
                .args
                .iter()
                .fold(Time::default(), |v, arg| v.merge(time(arg, bindings)));
            if let Expr::Path(function) = &*call.func {
                let name = last_name(&function.path);
                let owner = function
                    .path
                    .segments
                    .iter()
                    .rev()
                    .nth(1)
                    .map(|part| part.ident.to_string());
                let clock = owner
                    .as_deref()
                    .and_then(|owner| rust_clock(owner, bindings));
                if name == "elapsed" && clock.is_some() {
                    if let Some(arg) = call.args.first() {
                        return elapsed_time(arg, bindings, clock);
                    }
                }
                value.calendar |= bindings.get(&name).is_some_and(|v| v.calendar)
                    || matches!(
                        name.as_str(),
                        "now_utc" | "utc_now" | "now_local" | "local_now" | "gettimeofday"
                    )
                    || name == "now"
                        && owner.as_deref().is_some_and(|owner| {
                            matches!(owner, "SystemTime" | "Utc" | "Local" | "OffsetDateTime")
                                || bindings.get(owner).is_some_and(|entry| entry.calendar)
                        });
                if name == "now" {
                    value.rust_clock = clock;
                }
                value.period |= method_period(&name)
                    || name == "new" && matches!(owner.as_deref(), Some("Days" | "Months"));
                value.fixed |= matches!(
                    name.as_str(),
                    "from_ymd" | "from_ymd_opt" | "from_calendar_date"
                ) && call.args.first().is_some_and(year_argument);
            }
            value
        }
        Expr::MethodCall(call) => {
            let name = call.method.to_string();
            if name == "elapsed" {
                return elapsed_time(&call.receiver, bindings, None);
            }
            if name == "output" {
                let mut argv = Vec::new();
                if date_argv(&call.receiver, &mut argv) {
                    return shell_reads::date_argv(&argv, bindings);
                }
            }
            let receiver = time(&call.receiver, bindings);
            let args = call
                .args
                .iter()
                .fold(Time::default(), |v, arg| v.merge(time(arg, bindings)));
            if matches!(
                name.as_str(),
                "duration_since" | "saturating_duration_since" | "signed_duration_since"
            ) && (matches!(receiver.rust_clock, Some(RustClock::Instant))
                || receiver.calendar && args.calendar
                || call.args.first().is_some_and(is_runtime_start))
            {
                return receiver.elapsed();
            }
            let mut value = receiver.merge(args);
            value.period |= method_period(&name);
            value.fixed |=
                name == "with_ymd_and_hms" && call.args.first().is_some_and(year_argument);
            if matches!(name.as_str(), "modified" | "created" | "accessed") {
                value.rust_clock = Some(RustClock::SystemTime);
            }
            value
        }
        Expr::Field(field) => time(&field.base, bindings),
        Expr::Reference(node) => time(&node.expr, bindings),
        Expr::Cast(node) => time(&node.expr, bindings),
        Expr::Group(node) => time(&node.expr, bindings),
        Expr::Paren(node) => time(&node.expr, bindings),
        Expr::Try(node) => time(&node.expr, bindings),
        Expr::Unary(node) => time(&node.expr, bindings),
        Expr::Closure(node) => time(&node.body, bindings),
        Expr::Let(node) => time(&node.expr, bindings),
        Expr::Macro(node) if matches!(last_name(&node.mac.path).as_str(), "date" | "datetime") => {
            Time {
                fixed: date_literal(&node.mac.tokens.to_string().replace(" - ", "-")),
                ..Time::default()
            }
        }
        _ => Time::default(),
    }
}

// Follow a literal Command builder through arg/args. A nonliteral date input is passed
// to date as an explicit input, so its existence alone cannot imply a live clock read.
fn date_argv(expr: &Expr, argv: &mut Vec<Option<String>>) -> bool {
    match expr {
        Expr::Call(call) => {
            matches!(&*call.func, Expr::Path(path) if last_name(&path.path) == "new")
                && call
                    .args
                    .first()
                    .and_then(literal)
                    .is_some_and(|program| program.rsplit('/').next() == Some("date"))
        }
        Expr::MethodCall(call) if date_argv(&call.receiver, argv) => {
            match call.method.to_string().as_str() {
                "arg" => argv.push(call.args.first().and_then(literal)),
                "args" => match call.args.first() {
                    Some(Expr::Array(array)) => argv.extend(array.elems.iter().map(literal)),
                    _ => return false,
                },
                _ => {}
            }
            true
        }
        _ => false,
    }
}

fn is_runtime_start(expr: &Expr) -> bool {
    matches!(expr, Expr::Path(path) if {
        let name = last_name(&path.path);
        let name = name.to_ascii_lowercase();
        matches!(
            name.as_str(),
            "start" | "started" | "started_at" | "start_time" | "begin" | "baseline"
                | "t0" | "began" | "before"
        )
    })
}

fn pattern_literals(pattern: &Pat, found: &mut impl FnMut(&syn::Lit, usize)) {
    match pattern {
        Pat::Lit(node) => found(&node.lit, node.span().start().line),
        Pat::Or(node) => {
            for case in &node.cases {
                pattern_literals(case, found);
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct Walker {
    bindings: Bindings,
    found: Vec<Finding>,
}

impl Walker {
    fn push(&mut self, line: usize, text: &str) {
        self.found.push(Finding {
            line,
            text: text.into(),
        });
    }

    fn bind(&mut self, name: String, expr: Option<&Expr>) {
        let value = expr.map_or_else(Time::default, |expr| time(expr, &self.bindings));
        self.bindings.insert(name, value);
    }

    fn seed_items<'a>(&mut self, items: impl Iterator<Item = &'a syn::Item>) {
        for item in items {
            if let syn::Item::Const(item) = item {
                self.bind(item.ident.to_string(), Some(&item.expr));
            }
        }
    }

    fn bind_parameter(&mut self, param: &syn::PatType) {
        if let Pat::Ident(binding) = &*param.pat {
            let value = with_type(Time::default(), &param.ty, &self.bindings);
            self.bindings.insert(binding.ident.to_string(), value);
        }
    }
}

impl<'ast> Visit<'ast> for Walker {
    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_file(&mut self, node: &'ast syn::File) {
        self.seed_items(node.items.iter());
        visit::visit_file(self, node);
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let outer = self.bindings.clone();
        if let Some((_, items)) = &node.content {
            self.seed_items(items.iter());
        }
        visit::visit_item_mod(self, node);
        self.bindings = outer;
    }

    fn visit_block(&mut self, node: &'ast syn::Block) {
        let outer = self.bindings.clone();
        self.seed_items(node.stmts.iter().filter_map(|stmt| match stmt {
            syn::Stmt::Item(item) => Some(item),
            _ => None,
        }));
        visit::visit_block(self, node);
        self.bindings = outer;
    }

    fn visit_signature(&mut self, node: &'ast syn::Signature) {
        for input in &node.inputs {
            if let syn::FnArg::Typed(param) = input {
                self.bind_parameter(param);
            }
        }
        visit::visit_signature(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let outer = self.bindings.clone();
        visit::visit_item_fn(self, node);
        self.bindings = outer;
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let outer = self.bindings.clone();
        visit::visit_impl_item_fn(self, node);
        self.bindings = outer;
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        let outer = self.bindings.clone();
        visit::visit_trait_item_fn(self, node);
        self.bindings = outer;
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        visit::visit_local(self, node);
        let (pattern, ty) = match &node.pat {
            Pat::Type(typed) => (&*typed.pat, Some(&*typed.ty)),
            pattern => (pattern, None),
        };
        if let Pat::Ident(binding) = pattern {
            let mut value = node
                .init
                .as_ref()
                .map_or_else(Time::default, |init| time(&init.expr, &self.bindings));
            if let Some(ty) = ty {
                value = with_type(value, ty, &self.bindings);
            }
            self.bindings.insert(binding.ident.to_string(), value);
        } else if let Pat::TupleStruct(binding) = pattern {
            if let [Pat::Ident(binding)] = binding.elems.iter().collect::<Vec<_>>()[..] {
                self.bind(
                    binding.ident.to_string(),
                    node.init.as_ref().map(|init| &*init.expr),
                );
            }
        }
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        let name = node.ident.to_string();
        if name == "OPTIONS" || name.ends_with("_OPTIONS") || name.ends_with("_FLAGS") {
            if let Expr::Array(options) = &*node.expr {
                for option in &options.elems {
                    if let Some(text) = literal(option)
                        .filter(|text| text.starts_with("--") && policy_date_option(text))
                    {
                        self.found
                            .push(option_finding(option.span().start().line, &text));
                    }
                }
            }
        }
        visit::visit_item_const(self, node);
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        struct Alias<'a>(&'a mut Bindings);
        impl<'ast> Visit<'ast> for Alias<'_> {
            fn visit_use_rename(&mut self, node: &'ast syn::UseRename) {
                let name = node.ident.to_string();
                let rust_clock = rust_clock(&name, self.0);
                let calendar = matches!(
                    name.as_str(),
                    "SystemTime" | "Utc" | "Local" | "OffsetDateTime"
                );
                if calendar || rust_clock.is_some() {
                    self.0.insert(
                        node.rename.to_string(),
                        Time {
                            calendar,
                            rust_clock,
                            ..Time::default()
                        },
                    );
                }
            }
        }
        Alias(&mut self.bindings).visit_use_tree(&node.tree);
    }

    fn visit_expr_assign(&mut self, node: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, node);
        if let Expr::Path(path) = &*node.left {
            self.bind(last_name(&path.path), Some(&node.right));
        }
    }

    fn visit_expr_binary(&mut self, node: &'ast syn::ExprBinary) {
        if matches!(
            node.op,
            BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_)
        ) {
            let (left, right) = (
                time(&node.left, &self.bindings),
                time(&node.right, &self.bindings),
            );
            if left.crosses(right) || right.crosses(left) {
                self.push(node.op.span().start().line, DATE_COMPARISON);
            }
        }
        visit::visit_expr_binary(self, node);
    }

    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        let current = time(&node.expr, &self.bindings);
        for arm in &node.arms {
            pattern_literals(&arm.pat, &mut |lit, line| match lit {
                syn::Lit::Str(text) if policy_date_option(&text.value()) => {
                    self.found.push(option_finding(line, &text.value()));
                }
                syn::Lit::Str(text) if current.matches_date(&text.value()) => {
                    self.push(line, DATE_SWITCH)
                }
                syn::Lit::Int(n) if current.matches_date(n.base10_digits()) => {
                    self.push(line, DATE_SWITCH);
                }
                _ => {}
            });
        }
        visit::visit_expr_match(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let Expr::Path(path) = &*node.func {
            let name = last_name(&path.path);
            let owner = path
                .path
                .segments
                .iter()
                .rev()
                .nth(1)
                .map(|part| part.ident.to_string());
            let definition = matches!(
                (owner.as_deref(), name.as_str()),
                (Some("Arg" | "Flag" | "OptionSpec"), "new") | (Some("Opt"), "value" | "flag")
            );
            if definition {
                self.option(node.args.first(), node.span().start().line);
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        let name = node.method.to_string();
        if name == "long" {
            self.option(node.args.first(), node.method.span().start().line);
        }
        if matches!(
            name.as_str(),
            "is_before" | "is_after" | "lt" | "le" | "gt" | "ge" | "cmp"
        ) {
            if let Some(arg) = node.args.first() {
                let (left, right) = (
                    time(&node.receiver, &self.bindings),
                    time(arg, &self.bindings),
                );
                if left.crosses(right) || right.crosses(left) {
                    self.push(node.method.span().start().line, DATE_COMPARISON);
                }
            }
        }
        visit::visit_expr_method_call(self, node);
    }

    fn visit_lit_str(&mut self, text: &'ast syn::LitStr) {
        let start = text.span().start().line;
        let multiline = text.span().end().line > start;
        for (offset, text) in shell_reads::source_reads(&text.value()) {
            let line = if multiline { start + offset } else { start };
            self.found.push(Finding { line, text });
        }
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        // In assertion and formatting macros the arguments are expressions. Other macro
        // grammars can contain arbitrary tokens, so the surrounding file remains scannable.
        use syn::parse::Parser;
        let expressions = syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated;
        if let Ok(args) = expressions.parse2(node.tokens.clone()) {
            for arg in &args {
                self.visit_expr(arg);
            }
        }
    }
}

impl Walker {
    fn option(&mut self, arg: Option<&Expr>, line: usize) {
        if let Some(option) = arg
            .and_then(literal)
            .filter(|text| policy_date_option(text))
        {
            self.found.push(option_finding(line, &option));
        }
    }
}

pub fn find(source: &str) -> Result<Vec<Finding>, String> {
    let parsed =
        syn::parse_file(source).map_err(|e| format!("line {}: {e}", e.span().start().line))?;
    let mut walker = Walker::default();
    walker.visit_file(&parsed);
    walker
        .found
        .sort_by(|a, b| (a.line, &a.text).cmp(&(b.line, &b.text)));
    Ok(walker.found)
}
