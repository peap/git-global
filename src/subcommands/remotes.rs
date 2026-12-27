//! The `remotes` subcommand: shows remotes for all known repos, with optional
//! filtering by URL pattern, path-only output, repos without remotes, or a
//! host summary.

use std::collections::{HashMap, HashSet};

use crate::config::Config;
use crate::errors::Result;
use crate::parallel::{default_parallelism, run_parallel};
use crate::repo::Repo;
use crate::report::Report;

/// Options controlling the behavior of the `remotes` subcommand.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RemotesOptions {
    /// Optional substring pattern matched against remote fetch/push URLs.
    pub pattern: Option<String>,
    /// Only output matching repo paths (without remote lines).
    pub paths_only: bool,
    /// Show repos that have no configured remotes.
    pub none: bool,
    /// Show unique remote hosts and repo counts.
    pub hosts: bool,
}

impl RemotesOptions {
    /// Parses `RemotesOptions` from a list of string arguments.
    pub fn from_args(args: &[String]) -> Self {
        let mut opts = RemotesOptions::default();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--paths-only" | "-l" => opts.paths_only = true,
                "--none" => opts.none = true,
                "--hosts" => opts.hosts = true,
                "--" => {
                    if let Some(pat) = iter.next() {
                        opts.pattern = Some(pat.clone());
                    }
                    break;
                }
                other => {
                    if opts.pattern.is_none() {
                        opts.pattern = Some(other.to_string());
                    }
                }
            }
        }
        opts
    }
}

/// Extracts the host portion of a git remote URL.
///
/// Handles standard URLs (`https://...`, `ssh://...`, `git://...`), SCP-like
/// SSH syntax (`git@host:path`), and local paths (`file://...`, `/path/...`).
pub fn extract_host(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return "(local)".to_string();
    }

    // Standard URL with scheme (e.g. https://, ssh://, git://, file://).
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return "(local)".to_string();
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host_port = authority
            .rsplit_once('@')
            .map(|(_, h)| h)
            .unwrap_or(authority);
        let host = strip_port(host_port);
        if host.is_empty() {
            return "(local)".to_string();
        }
        return host.to_string();
    }

    // Local paths starting with '/', '.', or '~'.
    if trimmed.starts_with('/')
        || trimmed.starts_with('.')
        || trimmed.starts_with('~')
    {
        return "(local)".to_string();
    }

    // SCP-like SSH syntax: [user@]host:path (no '/' before ':').
    if let Some((before_colon, after_colon)) = trimmed.split_once(':') {
        // Avoid treating Windows drive letters (e.g. C:\foo or C:/foo) as hosts.
        let is_windows_drive = before_colon.len() == 1
            && before_colon.chars().all(|c| c.is_ascii_alphabetic())
            && (after_colon.starts_with('\\') || after_colon.starts_with('/'));
        if !is_windows_drive && !before_colon.contains('/') {
            let host = before_colon
                .rsplit_once('@')
                .map(|(_, h)| h)
                .unwrap_or(before_colon);
            let host = strip_port(host);
            if !host.is_empty() {
                return host.to_string();
            }
        }
    }

    "(local)".to_string()
}

fn strip_port(host_port: &str) -> &str {
    if host_port.starts_with('[') {
        if let Some(end) = host_port.find(']') {
            return &host_port[..=end];
        }
        return host_port;
    }
    host_port
        .split_once(':')
        .map(|(h, _)| h)
        .unwrap_or(host_port)
}

/// Runs the `remotes` subcommand.
pub fn execute(mut config: Config, opts: RemotesOptions) -> Result<Report> {
    let verbose = config.verbose;
    let repos = config.get_repos();
    let mut report = Report::new(&repos);

    let results = run_parallel(repos, default_parallelism(), |repo| {
        repo.get_remotes_and_head()
    });

    if opts.hosts {
        let mut host_counts: HashMap<String, usize> = HashMap::new();
        for (_path, (_head, remotes)) in results {
            let mut repo_hosts: HashSet<String> = HashSet::new();
            for remote in remotes {
                for url in remote.urls() {
                    if let Some(ref pat) = opts.pattern
                        && !url.contains(pat.as_str())
                    {
                        continue;
                    }
                    repo_hosts.insert(extract_host(url));
                }
            }
            for host in repo_hosts {
                *host_counts.entry(host).or_insert(0) += 1;
            }
        }

        let mut sorted: Vec<(String, usize)> =
            host_counts.into_iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        for (host, count) in sorted {
            let label = if count == 1 { "repo" } else { "repos" };
            report.add_message(format!("{} ({} {})", host, count, label));
        }

        return Ok(report);
    }

    if opts.none {
        for (path, (_head, remotes)) in results {
            if remotes.is_empty() {
                let repo = Repo::new(path);
                report.add_repo_message(&repo, String::new());
            }
        }
        return Ok(report);
    }

    if !opts.paths_only {
        report.pad_repo_output();
    }

    for (path, (head_info, remotes)) in results {
        let matches = match opts.pattern {
            Some(ref pat) => remotes.iter().any(|r| r.matches(pat)),
            None => !remotes.is_empty(),
        };
        if !matches {
            continue;
        }

        let repo = Repo::new(path);
        if opts.paths_only {
            report.add_repo_message(&repo, String::new());
        } else {
            if let Some(head) = head_info {
                report.add_repo_message(&repo, head.format_line());
            }
            for remote in remotes {
                for line in remote.format_lines(verbose) {
                    report.add_repo_message(&repo, line);
                }
            }
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_host() {
        assert_eq!(
            extract_host("https://github.com/peap/git-global.git"),
            "github.com"
        );
        assert_eq!(
            extract_host("https://user:pass@gitlab.example.com:8443/a/b.git"),
            "gitlab.example.com"
        );
        assert_eq!(
            extract_host("ssh://git@old-server.lan:2222/peap/repo.git"),
            "old-server.lan"
        );
        assert_eq!(
            extract_host("git://git.kernel.org/pub/scm/git/git.git"),
            "git.kernel.org"
        );
        assert_eq!(
            extract_host("git@old-server.lan:peap/repo.git"),
            "old-server.lan"
        );
        assert_eq!(extract_host("my-alias:peap/repo.git"), "my-alias");
        assert_eq!(extract_host("ssh://git@[::1]:2222/repo.git"), "[::1]");
        assert_eq!(extract_host("file:///srv/git/repo.git"), "(local)");
        assert_eq!(extract_host("/srv/git/repo.git"), "(local)");
        assert_eq!(extract_host("../bare.git"), "(local)");
        assert_eq!(extract_host(r"C:\Users\me\repo.git"), "(local)");
    }
}
