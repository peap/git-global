//! Git repository representation for git-global.

use std::cell::OnceCell;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

/// Information about a git remote configured in a repository.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteInfo {
    pub name: String,
    pub url: Option<String>,
    pub push_url: Option<String>,
    /// The remote's default branch from `refs/remotes/<name>/HEAD`, if set.
    pub default_branch: Option<String>,
}

/// Information about a repository's currently checked out `HEAD` and its
/// upstream tracking branch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HeadInfo {
    /// Checked out on a local branch, optionally tracking an upstream branch
    /// (e.g. `origin/main`).
    Branch {
        name: String,
        upstream: Option<String>,
    },
    /// Detached `HEAD`, optionally with a short commit hash.
    Detached {
        short_oid: Option<String>,
    },
}

impl HeadInfo {
    /// Formats `HEAD` information as a single display line.
    pub fn format_line(&self) -> String {
        match self {
            HeadInfo::Branch {
                name,
                upstream: Some(upstream),
            } => format!("HEAD\t{} -> {}", name, upstream),
            HeadInfo::Branch {
                name,
                upstream: None,
            } => format!("HEAD\t{} (no upstream)", name),
            HeadInfo::Detached {
                short_oid: Some(oid),
            } => format!("HEAD\t(detached at {})", oid),
            HeadInfo::Detached {
                short_oid: None,
            } => "HEAD\t(detached)".to_string(),
        }
    }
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
    /// `(fetch)` and `(push)` lines like `git remote -v`. If the remote has a
    /// default branch (`refs/remotes/<name>/HEAD`), `[HEAD: <branch>]` is
    /// appended to the fetch (or single) line.
    pub fn format_lines(&self, verbose: bool) -> Vec<String> {
        let mut lines = Vec::new();
        let has_distinct_push =
            self.push_url.is_some() && self.push_url != self.url;
        let head_suffix = self
            .default_branch
            .as_deref()
            .map(|b| format!(" [HEAD: {}]", b))
            .unwrap_or_default();

        if verbose || has_distinct_push {
            if let Some(ref url) = self.url {
                lines.push(format!(
                    "{}\t{} (fetch){}",
                    self.name, url, head_suffix
                ));
            }
            if let Some(ref push_url) =
                self.push_url.as_ref().or(self.url.as_ref())
            {
                let suffix = if self.url.is_none() {
                    head_suffix.as_str()
                } else {
                    ""
                };
                lines.push(format!(
                    "{}\t{} (push){}",
                    self.name, push_url, suffix
                ));
            }
        } else if let Some(ref url) = self.url {
            lines.push(format!("{}\t{}{}", self.name, url, head_suffix));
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
        match git2_repo.statuses(Some(&mut status_opts)) {
            Ok(statuses) => format_git2_statuses(&git2_repo, &statuses),
            Err(err) => self
                .get_status_lines_from_git(
                    git2::StatusShow::IndexAndWorkdir,
                    true,
                )
                .unwrap_or_else(|| {
                    panic!("Could not get statuses for {}: {}.", self, err)
                }),
        }
    }

    /// Returns "short format" status output for the given status view and
    /// untracked-files setting.
    pub fn get_status_lines_with(
        &self,
        show: git2::StatusShow,
        include_untracked: bool,
    ) -> Vec<String> {
        let mut status_opts = git2::StatusOptions::new();
        status_opts
            .show(show)
            .include_untracked(include_untracked)
            .include_ignored(false);
        let git2_repo = self.as_git2_repo();
        match git2_repo.statuses(Some(&mut status_opts)) {
            Ok(statuses) => format_git2_statuses(&git2_repo, &statuses),
            Err(err) => self
                .get_status_lines_from_git(show, include_untracked)
                .unwrap_or_else(|| {
                    panic!("Could not get statuses for {}: {}.", self, err)
                }),
        }
    }

    /// Falls back to running `git status --porcelain=v1` when libgit2 cannot
    /// read the repository's status (e.g. sparse-index repositories).
    fn get_status_lines_from_git(
        &self,
        show: git2::StatusShow,
        include_untracked: bool,
    ) -> Option<Vec<String>> {
        let untracked_arg = match show {
            git2::StatusShow::Index => "--untracked-files=no",
            _ if include_untracked => "--untracked-files=normal",
            _ => "--untracked-files=no",
        };
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.path)
            .args([
                "-c",
                "core.quotePath=false",
                "status",
                "--porcelain=v1",
                untracked_arg,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Some(parse_porcelain_status(&stdout, show))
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
        get_remotes_from_git2(&git2_repo)
    }

    /// Returns information about the currently checked out `HEAD` and its
    /// upstream tracking branch.
    pub fn get_head_info(&self) -> Option<HeadInfo> {
        let git2_repo = self.as_git2_repo();
        get_head_info_from_git2(&git2_repo)
    }

    /// Returns both `HEAD` information and the configured remotes (sorted by
    /// name), opening the underlying repository only once.
    pub fn get_remotes_and_head(&self) -> (Option<HeadInfo>, Vec<RemoteInfo>) {
        let git2_repo = self.as_git2_repo();
        (
            get_head_info_from_git2(&git2_repo),
            get_remotes_from_git2(&git2_repo),
        )
    }
}

fn get_remotes_from_git2(git2_repo: &git2::Repository) -> Vec<RemoteInfo> {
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
                default_branch: get_remote_default_branch(git2_repo, name),
            })
        })
        .collect();
    remotes.sort_by(|a, b| a.name.cmp(&b.name));
    remotes
}

fn get_remote_default_branch(
    git2_repo: &git2::Repository,
    remote_name: &str,
) -> Option<String> {
    let head_ref_name = format!("refs/remotes/{}/HEAD", remote_name);
    let reference = git2_repo.find_reference(&head_ref_name).ok()?;
    let target = reference.symbolic_target().ok()??;
    let prefix = format!("refs/remotes/{}/", remote_name);
    target.strip_prefix(&prefix).map(|s| s.to_string())
}

fn resolve_configured_upstream(
    git2_repo: &git2::Repository,
    branch_refname: &str,
) -> Option<String> {
    let buf = git2_repo.branch_upstream_name(branch_refname).ok()?;
    let upstream_ref = buf.as_str().ok()?;
    Some(
        upstream_ref
            .strip_prefix("refs/remotes/")
            .or_else(|| upstream_ref.strip_prefix("refs/heads/"))
            .unwrap_or(upstream_ref)
            .to_string(),
    )
}

fn get_head_info_from_git2(git2_repo: &git2::Repository) -> Option<HeadInfo> {
    match git2_repo.head() {
        Ok(head) => {
            if head.is_branch() {
                let name = head.shorthand().ok()?.to_string();
                let refname = head.name().ok().map(|s| s.to_string());
                let branch = git2::Branch::wrap(head);
                let upstream = branch
                    .upstream()
                    .ok()
                    .and_then(|u| u.name().ok().flatten().map(str::to_string))
                    .or_else(|| {
                        refname.as_deref().and_then(|r| {
                            resolve_configured_upstream(git2_repo, r)
                        })
                    });
                Some(HeadInfo::Branch {
                    name,
                    upstream,
                })
            } else {
                let short_oid = head.peel_to_commit().ok().and_then(|c| {
                    c.as_object()
                        .short_id()
                        .ok()
                        .and_then(|b| b.as_str().ok().map(str::to_string))
                });
                Some(HeadInfo::Detached {
                    short_oid,
                })
            }
        }
        Err(err) if err.code() == git2::ErrorCode::UnbornBranch => {
            let reference = git2_repo.find_reference("HEAD").ok()?;
            let target = reference.symbolic_target().ok()??;
            let name = target.strip_prefix("refs/heads/")?.to_string();
            let upstream = resolve_configured_upstream(git2_repo, target);
            Some(HeadInfo::Branch {
                name,
                upstream,
            })
        }
        Err(_) => None,
    }
}

impl fmt::Display for Repo {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.path())
    }
}

/// Formats `git2::Statuses` entries into short-format status lines, ignoring
/// spurious working-tree deletions for `SKIP_WORKTREE` (sparse-checkout) index
/// entries.
fn format_git2_statuses(
    git2_repo: &git2::Repository,
    statuses: &git2::Statuses<'_>,
) -> Vec<String> {
    let index = OnceCell::new();
    let mut lines = Vec::new();
    for entry in statuses.iter() {
        let path = entry.path().unwrap();
        let mut status = entry.status();
        if status.is_wt_deleted() {
            let idx = index.get_or_init(|| git2_repo.index().ok());
            if let Some(idx) = idx
                && let Some(idx_entry) = idx.get_path(Path::new(path), 0)
                && git2::IndexEntryExtendedFlag::from_bits_truncate(
                    idx_entry.flags_extended,
                )
                .is_skip_worktree()
            {
                status.remove(git2::Status::WT_DELETED);
            }
        }
        if status.is_empty() {
            continue;
        }
        let status_for_path = get_short_format_status(status);
        lines.push(format!("{} {}", status_for_path, path));
    }
    lines
}

/// Parses `git status --porcelain=v1` output into short-format status lines
/// filtered by `show`.
fn parse_porcelain_status(output: &str, show: git2::StatusShow) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let bytes = line.as_bytes();
            if bytes.len() < 4 || bytes[2] != b' ' {
                return None;
            }
            let x = bytes[0] as char;
            let y = bytes[1] as char;
            let path = &line[3..];
            match show {
                git2::StatusShow::IndexAndWorkdir => Some(line.to_string()),
                git2::StatusShow::Index => {
                    if x != ' ' && x != '?' && x != '!' {
                        Some(format!("{}  {}", x, path))
                    } else {
                        None
                    }
                }
                git2::StatusShow::Workdir => {
                    if x == '?' && y == '?' {
                        Some(line.to_string())
                    } else if y != ' ' && y != '!' {
                        Some(format!(" {} {}", y, path))
                    } else {
                        None
                    }
                }
            }
        })
        .collect()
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

    fn run_git(repo_path: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo_path)
            .args(args)
            .output()
            .expect("failed to run git");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn setup_multi_dir_repo(env: &mut TestEnv, name: &str) -> PathBuf {
        let repo_path = env.tempdir.path().join(name);
        env.create_repo(name).build();
        std::fs::create_dir_all(repo_path.join("dir1")).unwrap();
        std::fs::create_dir_all(repo_path.join("dir2/sub")).unwrap();
        std::fs::write(repo_path.join("root.txt"), "root\n").unwrap();
        std::fs::write(repo_path.join("dir1/a.txt"), "a\n").unwrap();
        std::fs::write(repo_path.join("dir1/del.txt"), "del\n").unwrap();
        std::fs::write(repo_path.join("dir2/b.txt"), "b\n").unwrap();
        std::fs::write(repo_path.join("dir2/sub/c.txt"), "c\n").unwrap();
        run_git(&repo_path, &["add", "."]);
        run_git(&repo_path, &["commit", "-m", "initial"]);
        repo_path
    }

    #[test]
    fn test_sparse_checkout_cone_status() {
        let mut env = TestEnv::new();
        let repo_path = setup_multi_dir_repo(&mut env, "repo_sparse_cone");
        run_git(&repo_path, &["sparse-checkout", "init", "--cone"]);
        run_git(&repo_path, &["sparse-checkout", "set", "dir1"]);

        let repo = Repo::new(&repo_path);
        assert!(
            repo.get_status_lines_with(git2::StatusShow::IndexAndWorkdir, true)
                .is_empty()
        );
        assert!(
            repo.get_status_lines_with(git2::StatusShow::Workdir, true)
                .is_empty()
        );
        assert!(
            repo.get_status_lines_with(git2::StatusShow::Index, true)
                .is_empty()
        );

        // Make real changes inside the checked-out cone.
        std::fs::write(repo_path.join("dir1/a.txt"), "modified\n").unwrap();
        std::fs::remove_file(repo_path.join("dir1/del.txt")).unwrap();
        std::fs::write(repo_path.join("dir1/new.txt"), "untracked\n").unwrap();
        std::fs::write(repo_path.join("dir1/staged.txt"), "staged\n").unwrap();
        run_git(&repo_path, &["add", "dir1/staged.txt"]);

        let status =
            repo.get_status_lines_with(git2::StatusShow::IndexAndWorkdir, true);
        assert!(status.contains(&" M dir1/a.txt".to_string()));
        assert!(status.contains(&" D dir1/del.txt".to_string()));
        assert!(status.contains(&"?? dir1/new.txt".to_string()));
        assert!(status.contains(&"A  dir1/staged.txt".to_string()));
        assert!(
            !status.iter().any(|l| l.contains("dir2/")),
            "sparse-excluded files should not appear: {:?}",
            status
        );

        let staged = repo.get_status_lines_with(git2::StatusShow::Index, true);
        assert_eq!(staged, vec!["A  dir1/staged.txt".to_string()]);

        let unstaged =
            repo.get_status_lines_with(git2::StatusShow::Workdir, false);
        assert!(unstaged.contains(&" M dir1/a.txt".to_string()));
        assert!(unstaged.contains(&" D dir1/del.txt".to_string()));
        assert!(!unstaged.iter().any(|l| l.contains("dir1/new.txt")));
        assert!(!unstaged.iter().any(|l| l.contains("dir2/")));
    }

    #[test]
    fn test_sparse_checkout_no_cone_status() {
        let mut env = TestEnv::new();
        let repo_path = setup_multi_dir_repo(&mut env, "repo_sparse_no_cone");
        run_git(&repo_path, &["sparse-checkout", "init", "--no-cone"]);
        run_git(&repo_path, &["sparse-checkout", "set", "dir1/"]);

        let repo = Repo::new(&repo_path);
        assert!(
            repo.get_status_lines_with(git2::StatusShow::IndexAndWorkdir, true)
                .is_empty()
        );
    }

    #[test]
    fn test_sparse_checkout_sparse_index_status() {
        let mut env = TestEnv::new();
        let repo_path = setup_multi_dir_repo(&mut env, "repo_sparse_index");
        run_git(
            &repo_path,
            &["sparse-checkout", "init", "--cone", "--sparse-index"],
        );
        run_git(&repo_path, &["sparse-checkout", "set", "dir1"]);

        let repo = Repo::new(&repo_path);
        assert!(
            repo.get_status_lines_with(git2::StatusShow::IndexAndWorkdir, true)
                .is_empty()
        );

        std::fs::write(repo_path.join("dir1/a.txt"), "modified\n").unwrap();
        std::fs::write(repo_path.join("dir1/new.txt"), "untracked\n").unwrap();
        std::fs::write(repo_path.join("dir1/staged.txt"), "staged\n").unwrap();
        run_git(&repo_path, &["add", "dir1/staged.txt"]);

        let status =
            repo.get_status_lines_with(git2::StatusShow::IndexAndWorkdir, true);
        assert!(status.contains(&" M dir1/a.txt".to_string()));
        assert!(status.contains(&"?? dir1/new.txt".to_string()));
        assert!(status.contains(&"A  dir1/staged.txt".to_string()));
        assert!(!status.iter().any(|l| l.contains("dir2/")));

        let status_no_untracked = repo
            .get_status_lines_with(git2::StatusShow::IndexAndWorkdir, false);
        assert!(!status_no_untracked.iter().any(|l| l.contains("new.txt")));

        let staged = repo.get_status_lines_with(git2::StatusShow::Index, true);
        assert_eq!(staged, vec!["A  dir1/staged.txt".to_string()]);

        let unstaged =
            repo.get_status_lines_with(git2::StatusShow::Workdir, true);
        assert!(unstaged.contains(&" M dir1/a.txt".to_string()));
        assert!(unstaged.contains(&"?? dir1/new.txt".to_string()));
        assert!(!unstaged.iter().any(|l| l.contains("staged.txt")));
    }

    #[test]
    fn test_parse_porcelain_status() {
        let output = concat!(
            " M dir1/a.txt\n",
            "A  dir1/staged.txt\n",
            "AM dir1/both.txt\n",
            "?? dir1/new.txt\n",
        );

        assert_eq!(
            parse_porcelain_status(output, git2::StatusShow::IndexAndWorkdir),
            vec![
                " M dir1/a.txt",
                "A  dir1/staged.txt",
                "AM dir1/both.txt",
                "?? dir1/new.txt",
            ]
        );
        assert_eq!(
            parse_porcelain_status(output, git2::StatusShow::Index),
            vec!["A  dir1/staged.txt", "A  dir1/both.txt"]
        );
        assert_eq!(
            parse_porcelain_status(output, git2::StatusShow::Workdir),
            vec![" M dir1/a.txt", " M dir1/both.txt", "?? dir1/new.txt"]
        );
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
        assert_eq!(remotes[1].default_branch, None);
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

    #[test]
    fn test_get_remotes_default_branch_and_head_info() {
        let mut env = TestEnv::new();
        let repo_path = env.tempdir.path().join("repo_tracking");
        let repo = Repo::new(&repo_path);

        env.create_repo("repo_tracking")
            .commit("file.txt", "content")
            .add_remote("origin", "https://github.com/peap/proj.git")
            .set_remote_head("origin", "main")
            .set_branch_upstream("master", "origin", "main")
            .build();

        let (head, remotes) = repo.get_remotes_and_head();
        assert_eq!(
            head,
            Some(HeadInfo::Branch {
                name: "master".to_string(),
                upstream: Some("origin/main".to_string()),
            })
        );
        assert_eq!(
            head.unwrap().format_line(),
            "HEAD\tmaster -> origin/main"
        );
        assert_eq!(remotes[0].default_branch.as_deref(), Some("main"));
        assert_eq!(
            remotes[0].format_lines(false),
            vec!["origin\thttps://github.com/peap/proj.git [HEAD: main]"]
        );
        assert_eq!(
            remotes[0].format_lines(true),
            vec![
                "origin\thttps://github.com/peap/proj.git (fetch) [HEAD: main]",
                "origin\thttps://github.com/peap/proj.git (push)",
            ]
        );

        // Detached HEAD
        let detached_path = env.tempdir.path().join("repo_detached");
        let detached_repo = Repo::new(&detached_path);
        env.create_repo("repo_detached")
            .commit("file.txt", "content")
            .detach_head()
            .build();
        let detached_head = detached_repo.get_head_info().unwrap();
        assert!(matches!(
            detached_head,
            HeadInfo::Detached {
                short_oid: Some(_)
            }
        ));
        assert!(detached_head.format_line().starts_with("HEAD\t(detached at "));

        // Unborn branch with no upstream
        let unborn_path = env.tempdir.path().join("repo_unborn");
        let unborn_repo = Repo::new(&unborn_path);
        env.create_repo("repo_unborn").build();
        assert_eq!(
            unborn_repo.get_head_info(),
            Some(HeadInfo::Branch {
                name: "master".to_string(),
                upstream: None,
            })
        );
        assert_eq!(
            unborn_repo.get_head_info().unwrap().format_line(),
            "HEAD\tmaster (no upstream)"
        );
    }
}
