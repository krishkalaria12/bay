//! Rewrites uBO network rules adblock-rust rejects (`$popup`, `$denyallow`, `$reason`, `$strict3p`,
//! `$doc` on `$csp`, `$popunder`, bare hostnames) and adds `$all` to hostname rules.

use crate::removeparam::is_type_option;

#[derive(Default)]
pub struct Adapted {
    pub main: String,
    pub popups: String,
}

pub fn adapt(list: &str) -> Adapted {
    let mut adapted = Adapted {
        main: String::with_capacity(list.len()),
        popups: String::new(),
    };
    for line in list.lines() {
        if !adapt_line(line.trim_end(), &mut adapted) {
            adapted.main.push_str(line);
            adapted.main.push('\n');
        }
    }
    adapted
}

pub fn block_documents_of_hostname_rules(list: &str) -> String {
    let mut rules = String::with_capacity(list.len());
    for line in list.lines() {
        rules.push_str(line);
        if is_hostname_rule(line.trim_end()) {
            rules.push_str("$all");
        }
        rules.push('\n');
    }
    rules
}

fn is_host_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')
}

fn is_hostname_rule(line: &str) -> bool {
    line.strip_prefix("||")
        .and_then(|r| r.strip_suffix('^'))
        .is_some_and(|host| host.contains('.') && host.bytes().all(is_host_char))
}

fn bare_hostname(line: &str) -> Option<&str> {
    let host = line.strip_prefix("*.").unwrap_or(line);
    let (_, tld) = host.rsplit_once('.')?;
    let valid = !host.starts_with(['.', '-', '_'])
        && tld.len() >= 2
        && (tld.bytes().all(|b| b.is_ascii_alphabetic()) || tld.starts_with("xn--"))
        && host.bytes().all(is_host_char);
    valid.then_some(host)
}

fn adapt_line(line: &str, adapted: &mut Adapted) -> bool {
    if let Some(host) = bare_hostname(line) {
        adapted.main.push_str(&format!("||{host}^\n"));
        return true;
    }
    const WORTH_PARSING: &[&str] = &[
        "popup",
        "popunder",
        "denyallow=",
        "reason=",
        "strict3p",
        "csp=",
    ];
    if !WORTH_PARSING.iter().any(|w| line.contains(w)) || is_not_network_rule(line) {
        return false;
    }
    let Some((pattern, options)) = split_rule(line) else {
        return false;
    };
    let mut kept = Vec::with_capacity(options.len());
    let (mut popup, mut popunder, mut changed) = (false, false, false);
    let mut denyallow = None;
    let has_csp = options.iter().any(|o| o.starts_with("csp="));
    for &option in &options {
        match option {
            "popup" => popup = true,
            "~popup" => {}
            "popunder" | "~popunder" => popunder = true,
            "strict3p" => {
                if !options.contains(&"3p") && !options.contains(&"third-party") {
                    kept.push("3p");
                }
            }
            "doc" | "document" if has_csp => {}
            _ if option.starts_with("reason=") => {}
            _ if let Some(hosts) = option.strip_prefix("denyallow=") => denyallow = Some(hosts),
            _ => {
                kept.push(option);
                continue;
            }
        }
        changed = true;
    }
    if !changed {
        return false;
    }
    if popunder {
        return true;
    }
    if popup {
        let context: Vec<&str> = kept
            .iter()
            .copied()
            .filter(|o| !is_type_option(o))
            .collect();
        push_rule(&mut adapted.popups, pattern, &["document"], &context);
        if !kept.iter().any(|o| is_type_option(o)) {
            return true;
        }
    }
    if let Some(hosts) = denyallow {
        if hosts.contains(['*', '~', '/']) {
            return false;
        }
        let context: Vec<&str> = kept.iter().copied().filter(|&o| o != "important").collect();
        for host in hosts.split('|').filter(|h| !h.is_empty()) {
            push_rule(&mut adapted.main, &format!("@@||{host}^"), &[], &context);
        }
    }
    push_rule(&mut adapted.main, pattern, &[], &kept);
    true
}

fn push_rule(list: &mut String, pattern: &str, first: &[&str], options: &[&str]) {
    list.push_str(pattern);
    let mut sep = '$';
    for option in first.iter().chain(options) {
        list.push(sep);
        list.push_str(option);
        sep = ',';
    }
    list.push('\n');
}

pub(crate) fn is_not_network_rule(line: &str) -> bool {
    line.starts_with(['!', '['])
        || ["##", "#@#", "#?#", "#$#", "#%#"]
            .iter()
            .any(|m| line.contains(m))
}

pub(crate) fn split_rule(line: &str) -> Option<(&str, Vec<&str>)> {
    let mut end = line.len();
    while let Some(at) = line[..end].rfind('$') {
        let options = split_options(&line[at + 1..]);
        if options.iter().all(|o| reads_as_option(o)) {
            return Some((&line[..at], options));
        }
        end = at;
    }
    None
}

fn split_options(text: &str) -> Vec<&str> {
    let (mut options, mut start, mut in_regex) = (Vec::new(), 0, false);
    let bytes = text.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'/' if in_regex || (at > 0 && bytes[at - 1] == b'=') => {
                if !in_regex || bytes.get(at + 1).is_none_or(|&next| next == b',') {
                    in_regex = !in_regex;
                }
            }
            b',' if !in_regex => {
                options.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    options.push(text[start..].trim());
    options
}

fn reads_as_option(option: &str) -> bool {
    let name = option
        .split('=')
        .next()
        .unwrap_or("")
        .trim_start_matches('~');
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn main(line: &str) -> String {
        adapt(line).main
    }

    #[test]
    fn a_bare_hostname_is_a_hostname_rule() {
        assert_eq!(main("t.co"), "||t.co^\n");
        assert_eq!(main("*.t.co"), "||t.co^\n");
        // Not hostnames: left for the parser as they are.
        assert_eq!(main("||t.co^"), "||t.co^\n");
        assert_eq!(main("/ads/banner."), "/ads/banner.\n");
        assert_eq!(main("example##.ad"), "example##.ad\n");
        assert_eq!(main("adserver"), "adserver\n");
        assert_eq!(main("_chartbeat.js"), "_chartbeat.js\n");
        assert_eq!(main("banner.468"), "banner.468\n");
    }

    #[test]
    fn leaves_other_rules_alone() {
        let list = "! a comment with popup\n||ads.example^$script\nexample.com##.popup\nexample.com##+js(reason=)\n/a$b/\n";
        let adapted = adapt(list);
        assert_eq!(adapted.main, list);
        assert!(adapted.popups.is_empty());
    }

    #[test]
    fn moves_popup_rules_to_their_own_list() {
        let adapted = adapt(
            "||ad.example^$popup\n/apop/*$doc,popup\n@@||ok.example^$popup,domain=a.example\n||b.example^$popup,3p\n",
        );
        assert_eq!(
            adapted.popups,
            "||ad.example^$document\n/apop/*$document\n@@||ok.example^$document,domain=a.example\n||b.example^$document,3p\n"
        );
        assert_eq!(adapted.main, "/apop/*$doc\n");
    }

    #[test]
    fn turns_denyallow_into_exceptions() {
        assert_eq!(
            main("*$script,3p,denyallow=a.example|b.example,domain=site.example\n"),
            "@@||a.example^$script,3p,domain=site.example\n@@||b.example^$script,3p,domain=site.example\n\
             *$script,3p,domain=site.example\n"
        );
    }

    #[test]
    fn drops_what_the_parser_would_reject_the_rule_for() {
        assert_eq!(
            main("||bad.example^$doc,reason=malicious\n"),
            "||bad.example^$doc\n"
        );
        assert_eq!(main("/a/$script,3p,strict3p\n"), "/a/$script,3p\n");
        assert_eq!(main("/a/$script,strict3p\n"), "/a/$script,3p\n");
        assert_eq!(
            main("||gg.example/r/$doc,csp=script-src 'none'\n"),
            "||gg.example/r/$csp=script-src 'none'\n"
        );
        assert_eq!(main("@@||a.example^$popunder,domain=b.example\n"), "");
    }

    #[test]
    fn hostname_rules_also_block_documents() {
        assert_eq!(
            block_documents_of_hostname_rules(
                "||ads.example^\n||ads.example/path^\n||ads.example^$script\n@@||ok.example^\n||tld^\n##.ad\n"
            ),
            "||ads.example^$all\n||ads.example/path^\n||ads.example^$script\n@@||ok.example^\n||tld^\n##.ad\n"
        );
    }

    #[test]
    fn finds_options_past_a_dollar_in_a_regex() {
        let (pattern, options) =
            split_rule("/^https:.*$/$script,reason=a,domain=b.example").unwrap();
        assert_eq!(pattern, "/^https:.*$/");
        assert_eq!(options, ["script", "reason=a", "domain=b.example"]);
        assert!(split_rule("/^https:.*$/").is_none());
        assert_eq!(
            split_options("removeparam=/a,b/,doc"),
            ["removeparam=/a,b/", "doc"]
        );
    }
}
