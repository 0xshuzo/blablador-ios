//! LaTeX maths for the terminal: turns common formulas into readable Unicode instead of showing raw commands.

/// Renders a LaTeX fragment (as `pulldown-cmark` gives it, without `$`/`\(`/`\[` delimiters) to Unicode text.
pub fn render(tex: &str) -> String {
    let text = tex.trim();
    let text = text.strip_prefix("$$").and_then(|t| t.strip_suffix("$$")).or_else(|| text.strip_prefix('$').and_then(|t| t.strip_suffix('$'))).unwrap_or(text);
    let text = text.strip_prefix("\\[").and_then(|t| t.strip_suffix("\\]")).or_else(|| text.strip_prefix("\\(").and_then(|t| t.strip_suffix("\\)"))).unwrap_or(text);
    render_into(text.trim())
}

fn render_into(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (out, _) = parse(&chars, 0, false);
    out
}

/// Parses until the end or until the closing brace when `until_brace` is set. Returns the text and the index after
/// the closing brace.
fn parse(chars: &[char], mut i: usize, until_brace: bool) -> (String, usize) {
    let mut out = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '}' && until_brace {
            return (out, i + 1);
        }
        match c {
            '\\' => {
                let (piece, next) = command(chars, i);
                out.push_str(&piece);
                i = next;
            }
            '^' | '_' => {
                let (group, next) = argument(chars, i + 1);
                let rendered = render_into(&group);
                out.push_str(&script(c, &rendered));
                i = next;
            }
            '{' => {
                let (inner, next) = parse(chars, i + 1, true);
                out.push_str(&inner);
                i = next;
            }
            '&' => {
                out.push(' ');
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    (out, i)
}

/// A command name or symbol at `\`; returns its rendering and the index after it.
fn command(chars: &[char], i: usize) -> (String, usize) {
    if i + 1 >= chars.len() {
        return ("\\".into(), i + 1);
    }
    let next = chars[i + 1];
    if next == '\\' {
        return ("\n".into(), i + 2);
    }
    if !next.is_ascii_alphabetic() {
        let piece = match next {
            ',' | ';' | ':' | ' ' | '!' => " ".to_string(),
            '&' => " ".into(),
            _ => next.to_string(),
        };
        return (piece, i + 2);
    }
    let mut j = i + 1;
    while j < chars.len() && chars[j].is_ascii_alphabetic() {
        j += 1;
    }
    let name: String = chars[i + 1..j].iter().collect();
    match name.as_str() {
        "frac" | "dfrac" | "tfrac" => {
            let (num, k) = argument(chars, j);
            let (den, k) = argument(chars, k);
            let n = render_into(&num);
            let d = render_into(&den);
            (format!("{}/{}", group(&n), group(&d)), k)
        }
        "sqrt" => {
            let mut k = j;
            let mut index = String::new();
            if k < chars.len() && chars[k] == '[' {
                let mut end = k + 1;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                index = render_into(&chars[k + 1..end].iter().collect::<String>());
                k = if end < chars.len() { end + 1 } else { end };
            }
            let (body, k) = argument(chars, k);
            let rendered = render_into(&body);
            let root = if index.is_empty() { "√".to_string() } else { format!("{}√", script('^', &index)) };
            (format!("{root}({rendered})"), k)
        }
        "text" | "textrm" | "mathrm" | "mathbf" | "mathit" | "operatorname" | "mathcal" | "mathbb" | "boldsymbol" => {
            let (body, k) = argument(chars, j);
            let rendered = if name == "text" || name == "textrm" { body.trim().to_string() } else { render_into(&body) };
            (rendered, k)
        }
        "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "displaystyle" | "textstyle" | "limits" | "nolimits" => (String::new(), j),
        "quad" | "qquad" => ("  ".into(), j),
        "cdot" | "times" => ("·".into(), j),
        "div" => ("÷".into(), j),
        "pm" => ("±".into(), j),
        "mp" => ("∓".into(), j),
        "le" | "leq" => ("≤".into(), j),
        "ge" | "geq" => ("≥".into(), j),
        "ne" | "neq" => ("≠".into(), j),
        "approx" => ("≈".into(), j),
        "equiv" => ("≡".into(), j),
        "infty" => ("∞".into(), j),
        "sum" => ("∑".into(), j),
        "prod" => ("∏".into(), j),
        "int" => ("∫".into(), j),
        "partial" => ("∂".into(), j),
        "nabla" => ("∇".into(), j),
        "to" | "rightarrow" => ("→".into(), j),
        "leftarrow" => ("←".into(), j),
        "leftrightarrow" => ("↔".into(), j),
        "Rightarrow" => ("⇒".into(), j),
        "Leftarrow" => ("⇐".into(), j),
        "Leftrightarrow" => ("⇔".into(), j),
        "in" => ("∈".into(), j),
        "notin" => ("∉".into(), j),
        "subset" => ("⊂".into(), j),
        "subseteq" => ("⊆".into(), j),
        "cup" => ("∪".into(), j),
        "cap" => ("∩".into(), j),
        "forall" => ("∀".into(), j),
        "exists" => ("∃".into(), j),
        "emptyset" | "varnothing" => ("∅".into(), j),
        "alpha" => ("α".into(), j),
        "beta" => ("β".into(), j),
        "gamma" => ("γ".into(), j),
        "delta" => ("δ".into(), j),
        "epsilon" | "varepsilon" => ("ε".into(), j),
        "zeta" => ("ζ".into(), j),
        "eta" => ("η".into(), j),
        "theta" => ("θ".into(), j),
        "iota" => ("ι".into(), j),
        "kappa" => ("κ".into(), j),
        "lambda" => ("λ".into(), j),
        "mu" => ("μ".into(), j),
        "nu" => ("ν".into(), j),
        "xi" => ("ξ".into(), j),
        "pi" => ("π".into(), j),
        "rho" => ("ρ".into(), j),
        "sigma" => ("σ".into(), j),
        "tau" => ("τ".into(), j),
        "upsilon" => ("υ".into(), j),
        "phi" | "varphi" => ("φ".into(), j),
        "chi" => ("χ".into(), j),
        "psi" => ("ψ".into(), j),
        "omega" => ("ω".into(), j),
        "Gamma" => ("Γ".into(), j),
        "Delta" => ("Δ".into(), j),
        "Theta" => ("Θ".into(), j),
        "Lambda" => ("Λ".into(), j),
        "Xi" => ("Ξ".into(), j),
        "Pi" => ("Π".into(), j),
        "Sigma" => ("Σ".into(), j),
        "Phi" => ("Φ".into(), j),
        "Psi" => ("Ψ".into(), j),
        "Omega" => ("Ω".into(), j),
        "ldots" | "cdots" | "dots" => ("…".into(), j),
        "sin" | "cos" | "tan" | "log" | "ln" | "exp" | "lim" | "max" | "min" => (name, j),
        _ => (format!("\\{name}"), j),
    }
}

/// Reads one argument at `i`: a braced group or a single character. Returns its source and the index after it.
fn argument(chars: &[char], i: usize) -> (String, usize) {
    let mut k = i;
    while k < chars.len() && chars[k].is_whitespace() {
        k += 1;
    }
    if k >= chars.len() {
        return (String::new(), k);
    }
    if chars[k] == '{' {
        let mut depth = 0usize;
        let start = k + 1;
        let mut end = start;
        while end < chars.len() {
            match chars[end] {
                '{' => depth += 1,
                '}' if depth == 0 => return (chars[start..end].iter().collect(), end + 1),
                '}' => depth -= 1,
                _ => {}
            }
            end += 1;
        }
        return (chars[start..].iter().collect(), end);
    }
    // A single command or character.
    if chars[k] == '\\' {
        let (piece, next) = command(chars, k);
        return (piece, next);
    }
    (chars[k].to_string(), k + 1)
}

fn group(text: &str) -> String {
    let count = text.chars().count();
    if count <= 1 || text.chars().all(|c| c.is_alphanumeric()) {
        text.to_string()
    } else {
        format!("({text})")
    }
}

fn script(marker: char, text: &str) -> String {
    let map = |c: char, superscript: bool| -> Option<char> {
        let table = if superscript {
            "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱ"
        } else {
            "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₒₓₕₖₗₘₙₚₛₜᵢⱼ"
        };
        let from = if superscript { "0123456789+-=()ni" } else { "0123456789+-=()aeoxhklmnpstij" };
        from.chars().position(|f| f == c).and_then(|idx| table.chars().nth(idx))
    };
    let superscript = marker == '^';
    if text.chars().all(|c| map(c, superscript).is_some()) && !text.is_empty() {
        return text.chars().filter_map(|c| map(c, superscript)).collect();
    }
    format!("{marker}({text})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_roots_and_scripts_become_unicode() {
        assert_eq!(render("\\frac{1}{2}"), "1/2");
        assert_eq!(render("\\frac{a+b}{c}"), "(a+b)/c");
        assert_eq!(render("\\sqrt{x^2+y^2}"), "√(x²+y²)");
        assert_eq!(render("x^{10} + y_i"), "x¹⁰ + yᵢ");
        assert_eq!(render("\\alpha \\le \\beta \\to \\infty"), "α ≤ β → ∞");
        assert_eq!(render("\\left( \\frac{\\pi}{2} \\right)"), "( π/2 )");
        assert_eq!(render("\\text{if } x \\ge 0"), "if x ≥ 0");
    }

    #[test]
    fn delimiters_are_stripped_and_unknown_commands_stay_readable() {
        assert_eq!(render("$x+1$"), "x+1");
        assert_eq!(render("\\[x+1\\]"), "x+1");
        assert_eq!(render("\\unknown{x}"), "\\unknownx");
    }
}
