//! A simulation or a machining job written up as a page that opens in any browser, on its own.

/// A heading, the column titles (none: no title row) and the rows.
pub type Table = (String, Vec<String>, Vec<Vec<String>>);

const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;max-width:46rem;margin:2rem auto;padding:0 1rem;color:#1d2129}table{border-collapse:collapse;width:100%}td,th{text-align:left;padding:.3rem .6rem;border-bottom:1px solid #d5d9e0}.verdict{font-size:1.2rem;font-weight:600}.notes{color:#59616e}";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `figure` is put in as it is, so it must be markup made here, with no names in it.
pub fn html(title: &str, verdict: &str, figure: &str, tables: &[Table], notes: &[&str]) -> String {
    let (title, verdict) = (esc(title), esc(verdict));
    let mut o = format!("<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title}</title>\n<style>{STYLE}</style></head><body>\n<h1>{title}</h1>\n<p class=\"verdict\">{verdict}</p>\n{figure}");
    for (heading, columns, rows) in tables {
        o += &format!("<h2>{}</h2>\n<table>\n", esc(heading));
        let row = |cells: &[String], tag: &str| format!("<tr>{}</tr>\n", cells.iter().map(|c| format!("<{tag}>{}</{tag}>", esc(c))).collect::<String>());
        if !columns.is_empty() {
            o += &row(columns, "th");
        }
        o.extend(rows.iter().map(|r| row(r, "td")));
        o += "</table>\n";
    }
    for n in notes {
        o += &format!("<p class=\"notes\">{}</p>\n", esc(n));
    }
    o + "</body></html>\n"
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_cannot_put_markup_in_a_report() {
        let t = vec![("Part <b>".to_string(), vec!["a".to_string()], vec![vec!["<script>x</script>".to_string()], vec!["R&D \"1\"".to_string()]])];
        let h = super::html("<i>name", "fine", "", &t, &["5 < 6"]);
        assert!(!h.contains("<script") && !h.contains("<i>") && !h.contains("<b>"));
        assert!(h.contains("<td>&lt;script&gt;x&lt;/script&gt;</td>") && h.contains("R&amp;D &quot;1&quot;") && h.contains("5 &lt; 6") && h.contains("<th>a</th>"));
    }
}
