//! relic: `/mcp`, the mcp servers this session can use and their tools.
//!
//! The model reaches servers through its `mcp` tool; this is the same list
//! for the person at the keyboard. It only reads: the servers in the mcp.json
//! files, the tool names seen the last time each one connected, and which of
//! them the session is connected to now.

/// One server as `/mcp` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Server {
    pub name: String,
    /// The program and its arguments, or the address of a remote server.
    pub start: String,
    /// The number of tools when the session is connected to it.
    pub connected: Option<usize>,
    pub tools: Vec<String>,
}

const SECRET_WORDS: &[&str] = &["key", "token", "secret", "pass", "auth", "bearer"];

fn names_a_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|word| lower.contains(word))
}

/// How a local server is started: the program's file name and its arguments,
/// with anything that looks like a credential left out.
pub(crate) fn start_line(command: &str, args: &[String]) -> String {
    let program = command
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or(command)
        .to_string();
    let mut out = vec![program];
    let mut hide_next = false;
    for arg in args {
        if hide_next {
            out.push("***".to_string());
            hide_next = false;
            continue;
        }
        match arg.split_once('=') {
            Some((name, _)) if names_a_secret(name) => out.push(format!("{name}=***")),
            _ => {
                hide_next = arg.starts_with('-') && !arg.contains('=') && names_a_secret(arg);
                out.push(arg.clone());
            }
        }
    }
    out.join(" ")
}

/// The address of a remote server without what follows `?` or `#`, and
/// without a user name or password.
pub(crate) fn address_line(url: &str) -> String {
    let cut = url
        .find(|c: char| c == '?' || c == '#')
        .unwrap_or(url.len());
    let plain = &url[..cut];
    match plain.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = match rest.find('/') {
                Some(at) => rest.split_at(at),
                None => (rest, ""),
            };
            let host = host.rsplit('@').next().unwrap_or(host);
            format!("{scheme}://{host}{path}")
        }
        None => plain.to_string(),
    }
}

/// The text of the report for a list of servers.
pub(crate) fn render(servers: &[Server], home_file: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    if servers.is_empty() {
        lines.push("No mcp servers are set up for this session.".to_string());
        lines.push("With --private none are loaded.".to_string());
        lines.push(String::new());
    }
    for server in servers {
        let state = match server.connected {
            Some(1) => "connected · 1 tool".to_string(),
            Some(count) => format!("connected · {count} tools"),
            None => "not connected".to_string(),
        };
        // a list item with indented lines under it, the way /skills prints:
        // plain lines after each other would be joined into one paragraph
        lines.push(format!("- {} · {state}", server.name));
        if !server.start.is_empty() {
            lines.push(format!("    starts with: {}", server.start));
        }
        if !server.tools.is_empty() {
            lines.push(format!("    tools: {}", server.tools.join(", ")));
        }
    }
    if !servers.is_empty() {
        lines.push(String::new());
    }
    lines.push(format!(
        "Servers come from {home_file}. Add one there, then start relic code again."
    ));
    lines.join("\n")
}

/// What `/mcp` prints. `connected` is the list the session already keeps:
/// each connected server and how many tools it has.
pub(crate) fn report(connected: &[(String, usize)]) -> String {
    let config = crate::mcp::McpConfig::load();
    let cache = crate::mcp::McpSchemaCache::load();
    let mut servers: Vec<Server> = Vec::new();
    for (name, server) in &config.servers {
        let start = match server.url.as_deref() {
            Some(url) if server.command.is_empty() => address_line(url),
            _ => start_line(&server.command, &server.args),
        };
        let mut tools: Vec<String> = Vec::new();
        if let Some(known) = cache.tools_for(name, server) {
            for tool in known {
                tools.push(tool.name.clone());
            }
        }
        tools.sort();
        let mut count: Option<usize> = None;
        for (known, tool_count) in connected {
            if known == name {
                count = Some(*tool_count);
            }
        }
        servers.push(Server {
            name: name.clone(),
            start,
            connected: count,
            tools,
        });
    }
    // A server the session is connected to but that is not in the files read
    // here (the session can read a project's own file).
    for (name, tool_count) in connected {
        if !servers.iter().any(|server| &server.name == name) {
            servers.push(Server {
                name: name.clone(),
                start: String::new(),
                connected: Some(*tool_count),
                tools: Vec::new(),
            });
        }
    }
    servers.sort_by(|a, b| a.name.cmp(&b.name));
    let home_file = match crate::storage::jcode_dir() {
        Ok(dir) => dir.join("mcp.json").display().to_string(),
        Err(_) => "mcp.json in relic code's home folder".to_string(),
    };
    render(&servers, &home_file)
}

#[cfg(test)]
mod tests {
    use super::{Server, address_line, render, start_line};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_string()).collect()
    }

    #[test]
    fn relic_mcp_lists_each_server_with_its_tools() {
        let servers = vec![
            Server {
                name: "notes".to_string(),
                start: "https://example.com/mcp".to_string(),
                connected: None,
                tools: Vec::new(),
            },
            Server {
                name: "studio".to_string(),
                start: "studio.exe mcp".to_string(),
                connected: Some(2),
                tools: vec!["browse".to_string(), "web_search".to_string()],
            },
        ];
        let text = render(&servers, "home/mcp.json");
        // each server is a list item with its details on indented lines
        assert!(text.contains("- studio · connected · 2 tools\n"), "{text}");
        assert!(text.contains("    starts with: studio.exe mcp\n"), "{text}");
        assert!(text.contains("    tools: browse, web_search\n"), "{text}");
        assert!(text.contains("- notes · not connected\n"), "{text}");
        assert!(text.contains("Servers come from home/mcp.json."), "{text}");
    }

    #[test]
    fn relic_mcp_says_so_when_there_are_no_servers() {
        let text = render(&[], "home/mcp.json");
        assert!(text.contains("No mcp servers"), "{text}");
        assert!(text.contains("home/mcp.json"), "{text}");
    }

    #[test]
    fn relic_mcp_start_lines_leave_credentials_out() {
        assert_eq!(start_line("C:\\apps\\studio.exe", &args(&["mcp"])), "studio.exe mcp");
        assert_eq!(
            start_line("/usr/bin/npx", &args(&["-y", "server", "--api-key", "abc123"])),
            "npx -y server --api-key ***"
        );
        assert_eq!(
            start_line("npx", &args(&["--token=abc123", "--port=8080", "run"])),
            "npx --token=*** --port=8080 run"
        );
        assert_eq!(
            address_line("https://user:pw@example.com/mcp?token=abc#x"),
            "https://example.com/mcp"
        );
        assert_eq!(address_line("http://localhost:9000"), "http://localhost:9000");
    }
}
