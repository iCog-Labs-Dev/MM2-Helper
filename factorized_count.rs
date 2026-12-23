use mork_expr::{Expr, Tag, byte_item, item_byte};
use pathmap::PathMap;
use pathmap::zipper::{Zipper, ZipperAbsolutePath, ZipperIteration, ZipperMoving};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Instant;

#[derive(Clone, Debug)]
enum PatternTerm {
    Variable(usize),
    Symbol(Vec<u8>),
    Expression(Vec<PatternTerm>),
}

enum CompiledTerm<'a> {
    Var(usize),
    Symbol(&'a [u8]),
    Expr(Vec<CompiledTerm<'a>>),
}

#[derive(Clone, Debug)]
struct Factor {
    variables: Vec<usize>,
    /// Packed MORK-encoded variable bindings (self-delimiting prefix codes) in
    /// `variables` order, mapped to multiplicity.
    rows: HashMap<Vec<u8>, u128>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MatchResult {
    Matched,
    NoMatch,
    Unsupported,
}

fn parse_pattern(
    bytes: &[u8],
    offset: &mut usize,
    next_variable: &mut usize,
) -> Option<PatternTerm> {
    let start = *offset;
    let tag = byte_item(*bytes.get(*offset)?);
    *offset += 1;
    match tag {
        Tag::NewVar => {
            let variable = *next_variable;
            *next_variable += 1;
            Some(PatternTerm::Variable(variable))
        }
        Tag::VarRef(variable) => Some(PatternTerm::Variable(variable as usize)),
        Tag::SymbolSize(size) => {
            let end = offset.checked_add(size as usize)?;
            let value = bytes.get(*offset..end)?.to_vec();
            *offset = end;
            Some(PatternTerm::Symbol(value))
        }
        Tag::Arity(arity) => {
            let mut children = Vec::with_capacity(arity as usize);
            for _ in 0..arity {
                children.push(parse_pattern(bytes, offset, next_variable)?);
            }
            debug_assert!(*offset > start);
            Some(PatternTerm::Expression(children))
        }
    }
}

/// Appends the longest constant MORK byte prefix before the first variable.
/// Returns `true` when the entire pattern is ground.
fn append_constant_prefix(pattern: &PatternTerm, out: &mut Vec<u8>) -> bool {
    match pattern {
        PatternTerm::Variable(_) => false,
        PatternTerm::Symbol(bytes) => {
            out.push(item_byte(Tag::SymbolSize(bytes.len() as u8)));
            out.extend_from_slice(bytes);
            true
        }
        PatternTerm::Expression(children) => {
            out.push(item_byte(Tag::Arity(children.len() as u8)));
            for child in children {
                if !append_constant_prefix(child, out) {
                    return false;
                }
            }
            true
        }
    }
}

/// Exact prefix seeking must not skip stored variables that could unify with
/// a fixed query term. Inspect sibling tag branches at each term boundary,
/// without scanning unrelated subtrees (such as the miner's scratch records).
fn prefix_has_variable_alternative(space: &PathMap<()>, prefix: &[u8]) -> bool {
    let mut zipper = space.read_zipper();
    let mut offset = 0;
    while offset < prefix.len() {
        if zipper
            .child_mask()
            .iter()
            .any(|b| matches!(byte_item(b), Tag::NewVar | Tag::VarRef(_)))
        {
            return true;
        }
        let start = offset;
        offset += 1;
        if let Tag::SymbolSize(size) = byte_item(prefix[start]) {
            offset += size as usize;
        }
        zipper.descend_to(&prefix[start..offset]);
    }
    false
}

/// Scans one complete MORK subterm starting at `*offset` without allocating.
/// Returns `Some((start, end, contains_variable))` on well-formed bytes.
#[inline]
fn scan_subterm(bytes: &[u8], offset: &mut usize) -> Option<(usize, usize, bool)> {
    let start = *offset;
    let mut remaining = 1usize;
    let mut contains_variable = false;
    while remaining > 0 {
        remaining -= 1;
        let tag = byte_item(*bytes.get(*offset)?);
        *offset += 1;
        match tag {
            Tag::NewVar | Tag::VarRef(_) => {
                contains_variable = true;
            }
            Tag::SymbolSize(size) => {
                let end = offset.checked_add(size as usize)?;
                if end > bytes.len() {
                    return None;
                }
                *offset = end;
            }
            Tag::Arity(arity) => {
                remaining += arity as usize;
            }
        }
    }
    Some((start, *offset, contains_variable))
}

fn collect_variables(pattern: &PatternTerm, variables: &mut BTreeSet<usize>) {
    match pattern {
        PatternTerm::Variable(variable) => {
            variables.insert(*variable);
        }
        PatternTerm::Expression(children) => {
            for child in children {
                collect_variables(child, variables);
            }
        }
        PatternTerm::Symbol(_) => {}
    }
}

fn compile_pattern<'a>(
    pattern: &'a PatternTerm,
    var_to_slot: &HashMap<usize, usize>,
) -> CompiledTerm<'a> {
    match pattern {
        PatternTerm::Variable(variable) => CompiledTerm::Var(var_to_slot[variable]),
        PatternTerm::Symbol(bytes) => CompiledTerm::Symbol(bytes.as_slice()),
        PatternTerm::Expression(children) => CompiledTerm::Expr(
            children
                .iter()
                .map(|child| compile_pattern(child, var_to_slot))
                .collect(),
        ),
    }
}

#[inline]
fn match_compiled(
    pattern: &CompiledTerm<'_>,
    bytes: &[u8],
    offset: &mut usize,
    bindings: &mut [Option<(usize, usize)>],
) -> MatchResult {
    match pattern {
        CompiledTerm::Var(slot) => {
            let Some((start, end, contains_variable)) = scan_subterm(bytes, offset) else {
                return MatchResult::Unsupported;
            };
            if contains_variable {
                return MatchResult::Unsupported;
            }
            let value = &bytes[start..end];
            match bindings[*slot] {
                Some((s, e)) if &bytes[s..e] != value => MatchResult::NoMatch,
                Some(_) => MatchResult::Matched,
                None => {
                    bindings[*slot] = Some((start, end));
                    MatchResult::Matched
                }
            }
        }
        CompiledTerm::Symbol(expected) => {
            let Some(&tag_byte) = bytes.get(*offset) else {
                return MatchResult::NoMatch;
            };
            match byte_item(tag_byte) {
                Tag::SymbolSize(size) => {
                    let start = *offset + 1;
                    let Some(end) = start.checked_add(size as usize) else {
                        return MatchResult::Unsupported;
                    };
                    let Some(actual) = bytes.get(start..end) else {
                        return MatchResult::Unsupported;
                    };
                    if actual == *expected {
                        *offset = end;
                        MatchResult::Matched
                    } else {
                        MatchResult::NoMatch
                    }
                }
                Tag::NewVar | Tag::VarRef(_) => MatchResult::Unsupported,
                _ => MatchResult::NoMatch,
            }
        }
        CompiledTerm::Expr(children) => {
            let Some(&tag_byte) = bytes.get(*offset) else {
                return MatchResult::NoMatch;
            };
            match byte_item(tag_byte) {
                Tag::Arity(arity) if arity as usize == children.len() => {
                    *offset += 1;
                    for child in children {
                        match match_compiled(child, bytes, offset, bindings) {
                            MatchResult::Matched => {}
                            other => return other,
                        }
                    }
                    MatchResult::Matched
                }
                Tag::NewVar | Tag::VarRef(_) => MatchResult::Unsupported,
                Tag::Arity(_) | Tag::SymbolSize(_) => MatchResult::NoMatch,
            }
        }
    }
}

#[inline]
fn add_row_weight(rows: &mut HashMap<Vec<u8>, u128>, key: &[u8], weight: u128) -> Option<()> {
    if let Some(entry) = rows.get_mut(key) {
        *entry = entry.checked_add(weight)?;
    } else {
        rows.insert(key.to_vec(), weight);
    }
    Some(())
}

fn row_spans(packed: &[u8], count: usize, spans: &mut Vec<(usize, usize)>) -> Option<()> {
    spans.clear();
    let mut offset = 0;
    for _ in 0..count {
        let (start, end, _) = scan_subterm(packed, &mut offset)?;
        spans.push((start, end));
    }
    if offset == packed.len() {
        Some(())
    } else {
        None
    }
}

fn build_factor(
    space: &PathMap<()>,
    pattern: &PatternTerm,
    prefix: &[u8],
    is_ground: bool,
    shared_vars: &HashSet<usize>,
) -> Option<Factor> {
    if prefix_has_variable_alternative(space, prefix) {
        return None;
    }
    if is_ground {
        let mut zipper = space.read_zipper();
        zipper.descend_to(prefix);
        let mut rows = HashMap::new();
        if zipper.is_val() {
            rows.insert(Vec::new(), 1);
        }
        return Some(Factor {
            variables: Vec::new(),
            rows,
        });
    }

    let mut variable_set = BTreeSet::new();
    collect_variables(pattern, &mut variable_set);
    let all_variables = variable_set.into_iter().collect::<Vec<_>>();
    let var_to_slot = all_variables
        .iter()
        .enumerate()
        .map(|(slot, var)| (*var, slot))
        .collect::<HashMap<_, _>>();
    let compiled = compile_pattern(pattern, &var_to_slot);

    // Project out clause-private variables immediately during matching.
    let mut keep_slots = Vec::new();
    let mut variables = Vec::new();
    for (slot, var) in all_variables.iter().enumerate() {
        if shared_vars.contains(var) {
            keep_slots.push(slot);
            variables.push(*var);
        }
    }

    let mut rows = HashMap::<Vec<u8>, u128>::new();
    let mut bindings = vec![None; all_variables.len()];
    let mut key_buf = Vec::new();
    let mut zipper = if prefix.is_empty() {
        space.read_zipper()
    } else {
        space.read_zipper_at_path(prefix)
    };

    while zipper.to_next_val() {
        let path = zipper.origin_path();
        bindings.fill(None);
        let mut offset = 0;
        match match_compiled(&compiled, path, &mut offset, &mut bindings) {
            MatchResult::Matched => {
                if offset != path.len() {
                    return None;
                }
                key_buf.clear();
                for &slot in &keep_slots {
                    let (start, end) = bindings[slot]?;
                    key_buf.extend_from_slice(&path[start..end]);
                }
                add_row_weight(&mut rows, &key_buf, 1)?;
            }
            MatchResult::NoMatch => {}
            MatchResult::Unsupported => return None,
        }
    }

    Some(Factor { variables, rows })
}

fn join(left: Factor, right: Factor) -> Option<Factor> {
    let left_positions = left
        .variables
        .iter()
        .enumerate()
        .map(|(index, variable)| (*variable, index))
        .collect::<HashMap<_, _>>();
    let right_positions = right
        .variables
        .iter()
        .enumerate()
        .map(|(index, variable)| (*variable, index))
        .collect::<HashMap<_, _>>();
    let shared_left = left
        .variables
        .iter()
        .filter(|variable| right_positions.contains_key(variable))
        .map(|variable| left_positions[variable])
        .collect::<Vec<_>>();
    let shared_right = left
        .variables
        .iter()
        .filter(|variable| right_positions.contains_key(variable))
        .map(|variable| right_positions[variable])
        .collect::<Vec<_>>();
    let right_extra_pos = right
        .variables
        .iter()
        .enumerate()
        .filter(|(_, variable)| !left_positions.contains_key(variable))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();

    let mut variables = left.variables.clone();
    variables.extend(right_extra_pos.iter().map(|&pos| right.variables[pos]));

    let mut spans = Vec::new();
    let mut key_buf = Vec::new();
    let mut extra_buf = Vec::new();
    let mut index = HashMap::<Vec<u8>, Vec<(Vec<u8>, u128)>>::new();
    for (row, weight) in right.rows {
        row_spans(&row, right.variables.len(), &mut spans)?;
        key_buf.clear();
        for &pos in &shared_right {
            let (s, e) = spans[pos];
            key_buf.extend_from_slice(&row[s..e]);
        }
        extra_buf.clear();
        for &pos in &right_extra_pos {
            let (s, e) = spans[pos];
            extra_buf.extend_from_slice(&row[s..e]);
        }
        index
            .entry(key_buf.clone())
            .or_default()
            .push((extra_buf.clone(), weight));
    }

    let mut rows = HashMap::<Vec<u8>, u128>::new();
    let mut out_buf = Vec::new();
    for (left_row, left_weight) in left.rows {
        row_spans(&left_row, left.variables.len(), &mut spans)?;
        key_buf.clear();
        for &pos in &shared_left {
            let (s, e) = spans[pos];
            key_buf.extend_from_slice(&left_row[s..e]);
        }
        let Some(matches) = index.get(key_buf.as_slice()) else {
            continue;
        };
        for (right_extra_bytes, right_weight) in matches {
            out_buf.clear();
            out_buf.extend_from_slice(&left_row);
            out_buf.extend_from_slice(right_extra_bytes);
            let product = left_weight.checked_mul(*right_weight)?;
            add_row_weight(&mut rows, &out_buf, product)?;
        }
    }

    Some(Factor { variables, rows })
}

fn eliminate(factor: Factor, variable: usize) -> Option<Factor> {
    let old_len = factor.variables.len();
    let position = factor.variables.iter().position(|item| *item == variable)?;
    let mut variables = factor.variables;
    variables.remove(position);
    let mut rows = HashMap::<Vec<u8>, u128>::new();
    let mut spans = Vec::new();
    let mut key_buf = Vec::new();
    for (row, weight) in factor.rows {
        row_spans(&row, old_len, &mut spans)?;
        let (drop_start, drop_end) = spans[position];
        key_buf.clear();
        key_buf.extend_from_slice(&row[..drop_start]);
        key_buf.extend_from_slice(&row[drop_end..]);
        add_row_weight(&mut rows, &key_buf, weight)?;
    }
    Some(Factor { variables, rows })
}

fn choose_variable(factors: &[Factor], variables: &HashSet<usize>) -> Option<usize> {
    variables.iter().copied().min_by_key(|variable| {
        let involved = factors
            .iter()
            .filter(|factor| factor.variables.contains(variable))
            .collect::<Vec<_>>();
        let neighbors = involved
            .iter()
            .flat_map(|factor| factor.variables.iter().copied())
            .filter(|neighbor| neighbor != variable)
            .collect::<HashSet<_>>();
        let input_rows = involved
            .iter()
            .map(|factor| factor.rows.len())
            .sum::<usize>();
        (neighbors.len(), input_rows, *variable)
    })
}

/// Count a conjunction through grouped variable elimination.
///
/// Returns `None` when the query uses a shape that cannot be evaluated without
/// changing MORK's normal unification semantics. Callers must then fall back to
/// the regular streaming matcher.
pub(crate) fn count(space: &PathMap<()>, query: Expr) -> Option<usize> {
    let started = Instant::now();
    let trace = std::env::var_os("MM2_FACTORIZED_TRACE").is_some();
    let bytes = unsafe { query.span().as_ref()? };
    let mut offset = 0;
    let mut next_variable = 0;
    let PatternTerm::Expression(mut query_items) =
        parse_pattern(bytes, &mut offset, &mut next_variable)?
    else {
        return None;
    };
    if offset != bytes.len() || query_items.is_empty() {
        return None;
    }
    match query_items.remove(0) {
        PatternTerm::Symbol(head) if head == b"," => {}
        _ => return None,
    }
    if query_items.is_empty() {
        return Some(1);
    }
    if trace {
        eprintln!("count-factorized start: {query_items:?}");
    }

    let mut var_clause_counts = HashMap::<usize, usize>::new();
    let mut prefixes = Vec::with_capacity(query_items.len());
    for pattern in &query_items {
        let mut vars = BTreeSet::new();
        collect_variables(pattern, &mut vars);
        for var in vars {
            *var_clause_counts.entry(var).or_default() += 1;
        }
        let mut prefix = Vec::new();
        let is_ground = append_constant_prefix(pattern, &mut prefix);
        prefixes.push((prefix, is_ground));
    }
    let shared_vars = var_clause_counts
        .into_iter()
        .filter(|&(_, count)| count > 1)
        .map(|(var, _)| var)
        .collect::<HashSet<_>>();

    // The miner supplies ascending single-clause support order. Preserve it,
    // so a known empty or selective clause is evaluated first.
    let mut factors = Vec::with_capacity(query_items.len());
    for idx in 0..query_items.len() {
        let (ref prefix, is_ground) = prefixes[idx];
        let factor = build_factor(space, &query_items[idx], prefix, is_ground, &shared_vars)?;
        if factor.rows.is_empty() {
            if trace {
                eprintln!(
                    "count-factorized finish: result=Some(0) elapsed={:?}",
                    started.elapsed()
                );
            }
            return Some(0);
        }
        factors.push(factor);
    }

    let mut variables = factors
        .iter()
        .flat_map(|factor| factor.variables.iter().copied())
        .collect::<HashSet<_>>();

    while let Some(variable) = choose_variable(&factors, &variables) {
        let mut involved = Vec::new();
        let mut remaining = Vec::new();
        for factor in factors {
            if factor.variables.contains(&variable) {
                involved.push(factor);
            } else {
                remaining.push(factor);
            }
        }
        // Start with the smallest actual table, then join larger tables.
        // Variable elimination can change table sizes after the initial plan.
        involved.sort_by_key(|factor| factor.rows.len());
        let mut involved = involved.into_iter();
        let mut combined = involved.next()?;
        for factor in involved {
            combined = join(combined, factor)?;
        }
        remaining.push(eliminate(combined, variable)?);
        factors = remaining;
        variables.remove(&variable);
    }

    let mut result = 1_u128;
    for factor in factors {
        result = result.checked_mul(*factor.rows.get(&Vec::new()).unwrap_or(&0))?;
    }
    let result = usize::try_from(result).ok();
    if trace {
        eprintln!(
            "count-factorized finish: result={result:?} elapsed={:?}",
            started.elapsed()
        );
    }
    result
}
