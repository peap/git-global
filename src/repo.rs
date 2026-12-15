//! Git repository representation for git-global.

use std::fmt;
use std::path::PathBuf;

use serde::Serialize;

/// Information about a git remote configured in a repository.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteInfo {
    pub name: String,
    pub url: Option<String>,
    pub push_url: Option<String>,
}

impl RemoteInfo {
    /// Returns true if either the fetch URL or push URL contains `pattern`.
    pub fn matches(&self, pattern: &str) -> bool {
        self.url.as_deref().is_some_and(|u| u.contains(pattern))
            || self
                .push_url
                .as_deref()
                .is_some_and(|u| u.contains(pattern))
    }

    /// Formats this remote as one or two display lines.
    ///
    /// When `verbose` is false, prints `name\turl` on a single line unless a
    /// distinct `pushurl` is configured, in which case both `(fetch)` and
    /// `(push)` lines are returned. When `verbose` is true, always prints
    /// `(fetch)` and `(push)` lines like `git remote -v`.
    pub fn format_lines(&self, verbose: bool) -> Vec<String> {
        let mut lines = Vec::new();
        let has_distinct_push =
            self.push_url.is_some() && self.push_url != self.url;

        if verbose || has_distinct_push {
            if let Some(ref url) = self.url {
                lines.push(format!("{}\t{} (fetch)", self.name, url));
            }
            if let Some(ref push_url) =
                self.push_url.as_ref().or(self.url.as_ref())
            {
                lines.push(format!("{}\t{} (push)", self.name, push_url));
            }
        } else if let Some(ref url) = self.url {
            lines.push(format!("{}\t{}", self.name, url));
        }

        lines
    }

    /// Returns all configured URLs for this remote (fetch and, if distinct,
    /// push).
    pub fn urls(&self) -> Vec<&str> {
        let mut urls = Vec::new();
        if let Some(ref url) = self.url {
            urls.push(url.as_str());
        }
        if let Some(ref push_url) = self.push_url
            && self.push_url != self.url
        {
            urls.push(push_url.as_str());
        }
        urls
    }
}

/// A git repository, represented by the full path to its base directory.
#[derive(Clone, Eq, Hash, PartialEq, Serialize)]
pub struct Repo {
    path: PathBuf,
}

impl Repo {
    pub fn new<P: Into<PathBuf>>(path: P) -> Repo {
        Repo {
            path: path.into(),
        }
    }

    /// Returns the `git2::Repository` equivalent of this repo.
    pub fn as_git2_repo(&self) -> ::git2::Repository {
        ::git2::Repository::open(&self.path).unwrap_or_else(|e| {
            panic!(
                "Could not open {} as a git repo: {:?}. Perhaps you should run \
                   `git global scan` again.",
                self.path.as_path().to_str().unwrap(),
                e
            )
        })
    }

    /// Returns the full path to the repo as a `String`.
    pub fn path(&self) -> String {
        self.path.to_str().unwrap().to_string()
    }

    /// Returns "short format" status output.
    pub fn get_status_lines(
        &self,
        mut status_opts: ::git2::StatusOptions,
    ) -> Vec<String> {
        let git2_repo = self.as_git2_repo();
        let statuses = git2_repo
            .statuses(Some(&mut status_opts))
            .unwrap_or_else(|_| panic!("Could not get statuses for {}.", self));
        statuses
            .iter()
            .map(|entry| {
                let path = entry.path().unwrap();
                let status = entry.status();
                let status_for_path = get_short_format_status(status);
                format!("{} {}", status_for_path, path)
            })
            .collect()
    }

    /// Transforms a git2::Branch into a git2::Commit
    fn branch_to_commit(branch: git2::Branch) -> Option<git2::Commit> {
        branch.into_reference().peel_to_commit().ok()
    }

    /// Walks through revisions, returning all ancestor Oids of a Commit
    fn get_log(
        repo: &git2::Repository,
        commit: git2::Commit,
    ) -> Vec<git2::Oid> {
        let mut revwalk = repo.revwalk().unwrap();
        revwalk.push(commit.id()).unwrap();
        revwalk.filter_map(|id| id.ok()).collect::<Vec<git2::Oid>>()
    }

    /// Returns true if commits of local branches are ahead of those on remote branches
    pub fn is_ahead(&self) -> bool {
        let repo = self.as_git2_repo();
        let local_branches = match repo.branches(Some(git2::BranchType::Local))
        {
            Ok(branches) => branches,
            Err(_) => return false,
        };
        let remote_branches =
            match repo.branches(Some(git2::BranchType::Remote)) {
                Ok(branches) => branches,
                Err(_) => return false,
            };

        let remote_commit_ids = remote_branches
            .filter_map(|branch| branch.ok().map(|b| b.0))
            .filter_map(Self::branch_to_commit)
            .flat_map(|commit| Self::get_log(&repo, commit))
            .collect::<Vec<_>>();

        #[allow(clippy::let_and_return)]
        let is_ahead = local_branches
            .filter_map(|branch| branch.ok().map(|b| b.0))
            .any(|branch| match Self::branch_to_commit(branch) {
                Some(commit) => !remote_commit_ids.contains(&commit.id()),
                None => false,
            });
        is_ahead
    }

    /// Returns the list of stash entries for the repo.
    pub fn get_stash_list(&self) -> Vec<String> {
        let mut stash = vec![];
        self.as_git2_repo()
            .stash_foreach(|index, name, _oid| {
                stash.push(format!("stash@{{{}}}: {}", index, name));
                true
            })
            .unwrap();
        stash
    }

    /// Returns the configured remotes for the repo, sorted by name.
    pub fn get_remotes(&self) -> Vec<RemoteInfo> {
        let git2_repo = self.as_git2_repo();
        let remote_names = match git2_repo.remotes() {
            Ok(names) => names,
            Err(_) => return vec![],
        };
        let mut remotes: Vec<RemoteInfo> = remote_names
            .iter()
            .flatten()
            .flatten()
            .filter_map(|name| {
                let remote = git2_repo.find_remote(name).ok()?;
                Some(RemoteInfo {
                    name: name.to_string(),
                    url: remote.url().ok().map(|s| s.to_string()),
                    push_url: remote
                        .pushurl()
                        .ok()
                        .flatten()
                        .map(|s| s.to_string()),
                })
            })
            .collect();
        remotes.sort_by(|a, b| a.name.cmp(&b.name));
        remotes
    }
}

impl fmt::Display for Repo {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.path())
    }
}

/// Translates a file's status flags to their "short format" representation.
///
/// Follows an example in the git2-rs crate's `examples/status.rs`.
fn get_short_format_status(status: ::git2::Status) -> String {
    let mut istatus = match status {
        s if s.is_index_new() => 'A',
        s if s.is_index_modified() => 'M',
        s if s.is_index_deleted() => 'D',
        s if s.is_index_renamed() => 'R',
        s if s.is_index_typechange() => 'T',
        _ => ' ',
    };
    let mut wstatus = match status {
        s if s.is_wt_new() => {
            if istatus == ' ' {
                istatus = '?';
            }
            '?'
        }
        s if s.is_wt_modified() => 'M',
        s if s.is_wt_deleted() => 'D',
        s if s.is_wt_renamed() => 'R',
        s if s.is_wt_typechange() => 'T',
        _ => ' ',
    };
    if status.is_ignored() {
        istatus = '!';
        wstatus = '!';
    }
    if status.is_conflicted() {
        istatus = 'C';
        wstatus = 'C';
    }
    format!("{}{}", istatus, wstatus)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::TestEnv;

    #[test]
    fn test_is_ahead() {
        let mut env = TestEnv::new();
        let repo_path = env.tempdir.path().join("repo_ahead");
        let repo = Repo::new(repo_path);

        // Create repo, commit, setup remote.
        // At this point, local and remote are in sync.
        env.create_repo("repo_ahead")
            .commit("file.txt", "content")
            .setup_remote()
            .build();

        assert!(!repo.is_ahead());

        // Commit again locally. Now ahead of remote.
        env.create_repo("repo_ahead")
            .commit("file.txt", "new content")
            .build();

        assert!(repo.is_ahead());
    }

    #[test]
    fn test_get_status_lines() {
        let mut env = TestEnv::new();
        let repo_path = env.tempdir.path().join("repo_status");
        let repo = Repo::new(repo_path);

        env.create_repo("repo_status")
            .commit("initial.txt", "content")
            .stage("staged.txt", "new file")
            .unstaged("unstaged.txt", "untracked file")
            .build();

        let mut opts = git2::StatusOptions::new();
        opts.include_untracked(true);
        let lines = repo.get_status_lines(opts);

        assert!(lines.iter().any(|l| l.starts_with("A  staged.txt")));
        assert!(lines.iter().any(|l| l.starts_with("?? unstaged.txt")));
    }

    #[test]
    fn test_get_stash_list() {
        let mut env = TestEnv::new();
        let repo_path = env.tempdir.path().join("repo_stash");
        let repo = Repo::new(repo_path);

        env.create_repo("repo_stash")
            .commit("file.txt", "content")
            .unstaged("file.txt", "modified")
            .stash("stash 1")
            .unstaged("file.txt", "modified again")
            .stash("stash 2")
            .build();

        let stashes = repo.get_stash_list();
        assert_eq!(stashes.len(), 2);
        // Stashes are usually LIFO, so stash 2 is at index 0
        assert!(stashes[0].contains("stash 2"));
        assert!(stashes[1].contains("stash 1"));
    }

    #[test]
    fn test_get_remotes() {
        let mut env = TestEnv::new();
        let repo_path = env.tempdir.path().join("repo_remotes");
        let repo = Repo::new(repo_path);

        env.create_repo("repo_remotes")
            .add_remote("upstream", "https://github.com/org/proj.git")
            .add_remote("origin", "git@old-server.lan:peap/proj.git")
            .set_remote_pushurl("origin", "git@new-server.lan:peap/proj.git")
            .build();

        let remotes = repo.get_remotes();
        assert_eq!(remotes.len(), 2);
        // Sorted by name: origin before upstream
        assert_eq!(remotes[0].name, "origin");
        assert_eq!(
            remotes[0].url.as_deref(),
            Some("git@old-server.lan:peap/proj.git")
        );
        assert_eq!(
            remotes[0].push_url.as_deref(),
            Some("git@new-server.lan:peap/proj.git")
        );
        assert_eq!(
            remotes[0].format_lines(false),
            vec![
                "origin\tgit@old-server.lan:peap/proj.git (fetch)",
                "origin\tgit@new-server.lan:peap/proj.git (push)",
            ]
        );

        assert_eq!(remotes[1].name, "upstream");
        assert_eq!(remotes[1].push_url, None);
        assert_eq!(
            remotes[1].format_lines(false),
            vec!["upstream\thttps://github.com/org/proj.git"]
        );
        assert_eq!(
            remotes[1].format_lines(true),
            vec![
                "upstream\thttps://github.com/org/proj.git (fetch)",
                "upstream\thttps://github.com/org/proj.git (push)",
            ]
        );
    }
}
