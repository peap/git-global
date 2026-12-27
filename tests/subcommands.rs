mod utils;

use std::env;
use std::io::Cursor;
use std::path::PathBuf;

use clap::crate_version;
use regex::{Regex, escape};

use git_global::test_utils::TestEnv;
use git_global::{Report, subcommands};

fn report_to_string(report: &Report) -> String {
    let mut out = Cursor::new(Vec::new());
    report.print(&mut out);
    String::from_utf8(out.into_inner()).unwrap()
}

#[test]
fn test_info() {
    utils::with_base_dir_of_three_repos(|mut config| {
        let basedir = config.basedir.clone();
        let cache = config
            .cache_file
            .clone()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        if config.manpage_file.is_none() {
            config.manpage_file = Some(PathBuf::from("/test"));
        }
        let manpage = config
            .manpage_file
            .clone()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let report = subcommands::info::execute(config).unwrap();
        let expected = vec![
            format!(r"^git-global {}$", crate_version!()),
            r"^============+".to_string(),
            r"^Number of repos: 3$".to_string(),
            format!(r"^Base directory: {}$", escape(basedir.to_str().unwrap())),
            r"^Ignored patterns:$".to_string(),
            r"^Default command: status$".to_string(),
            r"^Verbose: false$".to_string(),
            r"^Show untracked: true$".to_string(),
            format!(r"^Cache file: {}$", escape(&cache)),
            r"^Cache file age: 0d, 0h, 0m, .s$".to_string(),
            format!(r"^Manpage file: {}$", escape(&manpage)),
            format!(r"^Detected OS: {}$", escape(env::consts::OS)),
            r"^$".to_string(),
        ];
        let output = report_to_string(&report);
        for (i, line) in output.lines().enumerate() {
            let pattern = &expected[i];
            let re = Regex::new(pattern).unwrap();
            assert!(
                re.is_match(line),
                "Line {} didn't match; got {}, want {}",
                i + 1,
                line,
                pattern
            )
        }
    });
}

#[test]
fn test_list() {
    utils::with_base_dir_of_three_repos(|config| {
        let basedir = config.basedir.clone();
        let report = subcommands::list::execute(config).unwrap();
        // There are no global messages; the per-repo messages are simply a list
        // of the repo paths themselves.
        let expected = [
            PathBuf::from(&basedir).join("a"),
            PathBuf::from(&basedir).join("b"),
            PathBuf::from(&basedir).join("c"),
        ];
        let output = report_to_string(&report);
        for (i, line) in output.lines().enumerate() {
            assert_eq!(expected[i].to_str().unwrap(), line);
        }
    });
}

#[test]
fn test_scan() {
    utils::with_base_dir_of_three_repos(|config| {
        let report = subcommands::scan::execute(config, vec![]).unwrap();
        // There is one global message about the three repos we found.
        assert_eq!(
            report_to_string(&report),
            "Found 3 repos. Use `git global list` to show them.\n"
        );
    });
}

#[test]
fn test_staged() {
    utils::with_base_dir_of_three_repos(|config| {
        let report = subcommands::staged::execute(config).unwrap();
        // There are no global messages.
        assert_eq!(report_to_string(&report), "");
    });
}

#[test]
fn test_stashes() {
    utils::with_base_dir_of_three_repos(|config| {
        let report = subcommands::stashed::execute(config).unwrap();
        // There are no global messages.
        assert_eq!(report_to_string(&report), "");
    });
}

#[test]
fn test_status() {
    utils::with_base_dir_of_three_repos(|config| {
        let report = subcommands::status::execute(config).unwrap();
        // There are no global messages.
        assert_eq!(report_to_string(&report), "");
    });
}

#[test]
fn test_unstaged() {
    utils::with_base_dir_of_three_repos(|config| {
        let report = subcommands::unstaged::execute(config).unwrap();
        // There are no global messages.
        assert_eq!(report_to_string(&report), "");
    });
}

#[test]
fn test_ahead() {
    let mut env = TestEnv::new();
    env.create_repo("repo-ahead")
        .commit("file.txt", "initial")
        .setup_remote()
        .commit("file.txt", "ahead")
        .build();

    let config = env.config();
    let repo_path = env.tempdir.path().join("repo-ahead");

    let report = subcommands::ahead::execute(config).unwrap();
    let output = report_to_string(&report);
    assert!(output.contains(repo_path.to_str().unwrap()));
}

#[test]
fn test_staged_with_changes() {
    let mut env = TestEnv::new();
    env.create_repo("repo-staged")
        .stage("staged.txt", "content")
        .build();

    let config = env.config();
    let repo_path = env.tempdir.path().join("repo-staged");

    let report = subcommands::staged::execute(config).unwrap();
    let output = report_to_string(&report);
    assert!(output.contains(repo_path.to_str().unwrap()));
}

#[test]
fn test_ignore_and_ignored() {
    let env = TestEnv::new();
    let gitconfig_path = env.write_gitconfig();

    let config = git_global::Config::from_gitconfig(&gitconfig_path);

    // Verify isolation: basedir should come from the gitconfig we wrote.
    assert_eq!(config.basedir, env.tempdir.path());

    subcommands::ignore::execute(config, "my-pattern").unwrap();

    let config = git_global::Config::from_gitconfig(&gitconfig_path);
    let report = subcommands::ignored::execute(config).unwrap();
    let output = report_to_string(&report);
    assert!(output.contains("my-pattern"));
}

#[test]
fn test_install_manpage_with_dest() {
    let env = TestEnv::new();
    let dest_path = env.tempdir.path().join("manpage.1");
    let config = env.config();

    let report =
        subcommands::install_manpage::execute(config, Some(dest_path.clone()))
            .unwrap();
    let output = report_to_string(&report);
    assert!(output.contains("Installed manpage to"));
    assert!(dest_path.exists());
    let content = std::fs::read_to_string(&dest_path).unwrap();
    assert!(content.contains(".TH git-global 1"));
}

#[test]
fn test_auto_install_manpage_setting() {
    let env = TestEnv::new();
    let mut config = env.config();
    let dest_path = env.tempdir.path().join("auto_manpage.1");

    // Disabled setting: should not write
    config.manpage_file = Some(dest_path.clone());
    config.auto_install_manpage = false;
    config.maybe_auto_install_manpage();
    assert!(!dest_path.exists());

    // Enabled setting: should write
    config.auto_install_manpage = true;
    config.maybe_auto_install_manpage();
    assert!(dest_path.exists());
}

#[test]
fn test_auto_install_manpage_upgrades() {
    let env = TestEnv::new();
    let mut config = env.config();
    let dest_path = env.tempdir.path().join("upgrade_manpage.1");

    // Write an older version of the manpage
    std::fs::write(&dest_path, "old manpage version 0.1.0").unwrap();

    config.manpage_file = Some(dest_path.clone());
    config.auto_install_manpage = true;
    config.maybe_auto_install_manpage();

    // Verify it was overwritten with current version
    let updated = std::fs::read_to_string(&dest_path).unwrap();
    assert!(updated.contains(clap::crate_version!()));
    assert!(updated.contains(".TH git-global 1"));
}

#[test]
fn test_status_sparse_checkout() {
    let mut env = TestEnv::new();
    let repo_path = env.tempdir.path().join("repo-sparse");
    env.create_repo("repo-sparse").build();

    std::fs::create_dir_all(repo_path.join("included")).unwrap();
    std::fs::create_dir_all(repo_path.join("excluded")).unwrap();
    std::fs::write(repo_path.join("included/a.txt"), "a\n").unwrap();
    std::fs::write(repo_path.join("excluded/b.txt"), "b\n").unwrap();

    for args in [
        &["add", "."][..],
        &["commit", "-m", "init"][..],
        &["sparse-checkout", "init", "--cone"][..],
        &["sparse-checkout", "set", "included"][..],
    ] {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo_path)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
    }

    // Clean sparse checkout should produce no output in status or unstaged.
    let report = subcommands::status::execute(env.config()).unwrap();
    assert_eq!(report_to_string(&report), "");

    let report = subcommands::unstaged::execute(env.config()).unwrap();
    assert_eq!(report_to_string(&report), "");

    // Modifying a file inside the sparse cone should still be reported.
    std::fs::write(repo_path.join("included/a.txt"), "changed\n").unwrap();
    let report = subcommands::status::execute(env.config()).unwrap();
    let output = report_to_string(&report);
    assert!(output.contains(" M included/a.txt"));
    assert!(!output.contains("excluded/b.txt"));
}

#[test]
fn test_remotes_default_and_pattern() {
    let mut env = TestEnv::new();
    env.create_repo("repo-old")
        .add_remote("origin", "git@old-server.lan:peap/repo-old.git")
        .add_remote("upstream", "https://github.com/other/repo-old.git")
        .build()
        .create_repo("repo-github")
        .add_remote("origin", "https://github.com/peap/repo-github.git")
        .build()
        .create_repo("repo-local-only")
        .build();

    let repo_old = env.tempdir.path().join("repo-old");
    let repo_github = env.tempdir.path().join("repo-github");
    let repo_local = env.tempdir.path().join("repo-local-only");

    // Default: shows repos with remotes, omits repos with no remotes
    let opts = subcommands::remotes::RemotesOptions::default();
    let report = subcommands::remotes::execute(env.config(), opts).unwrap();
    let output = report_to_string(&report);
    assert!(output.contains(repo_old.to_str().unwrap()));
    assert!(output.contains("origin\tgit@old-server.lan:peap/repo-old.git"));
    assert!(output.contains("upstream\thttps://github.com/other/repo-old.git"));
    assert!(output.contains(repo_github.to_str().unwrap()));
    assert!(!output.contains(repo_local.to_str().unwrap()));

    // Pattern filter: matches repo-old, shows ALL its remotes (including upstream)
    let opts = subcommands::remotes::RemotesOptions {
        pattern: Some("old-server.lan".to_string()),
        ..Default::default()
    };
    let report = subcommands::remotes::execute(env.config(), opts).unwrap();
    let output = report_to_string(&report);
    assert!(output.contains(repo_old.to_str().unwrap()));
    assert!(output.contains("origin\tgit@old-server.lan:peap/repo-old.git"));
    assert!(output.contains("upstream\thttps://github.com/other/repo-old.git"));
    assert!(!output.contains(repo_github.to_str().unwrap()));
    assert!(!output.contains(repo_local.to_str().unwrap()));

    // Paths-only with pattern: prints only the matching repo path
    let opts = subcommands::remotes::RemotesOptions {
        pattern: Some("old-server.lan".to_string()),
        paths_only: true,
        ..Default::default()
    };
    let report = subcommands::remotes::execute(env.config(), opts).unwrap();
    let output = report_to_string(&report);
    assert_eq!(output.trim(), repo_old.to_str().unwrap());
}

#[test]
fn test_remotes_none_and_hosts() {
    let mut env = TestEnv::new();
    env.create_repo("repo-a")
        .add_remote("origin", "git@old-server.lan:peap/a.git")
        .add_remote("mirror", "ssh://git@old-server.lan:2222/peap/a.git")
        .add_remote("github", "https://github.com/peap/a.git")
        .build()
        .create_repo("repo-b")
        .add_remote("origin", "https://github.com/peap/b.git")
        .build()
        .create_repo("repo-c")
        .build();

    let repo_a = env.tempdir.path().join("repo-a");
    let repo_c = env.tempdir.path().join("repo-c");

    // --none: shows only repo-c
    let opts = subcommands::remotes::RemotesOptions {
        none: true,
        ..Default::default()
    };
    let report = subcommands::remotes::execute(env.config(), opts).unwrap();
    let output = report_to_string(&report);
    assert_eq!(output.trim(), repo_c.to_str().unwrap());
    assert!(!output.contains(repo_a.to_str().unwrap()));

    // --hosts: github.com has 2 repos, old-server.lan has 1 repo (deduped)
    let opts = subcommands::remotes::RemotesOptions {
        hosts: true,
        ..Default::default()
    };
    let report = subcommands::remotes::execute(env.config(), opts).unwrap();
    let output = report_to_string(&report);
    assert_eq!(output, "github.com (2 repos)\nold-server.lan (1 repo)\n");

    // --hosts with pattern: only matching host
    let opts = subcommands::remotes::RemotesOptions {
        pattern: Some("old-server".to_string()),
        hosts: true,
        ..Default::default()
    };
    let report = subcommands::remotes::execute(env.config(), opts).unwrap();
    let output = report_to_string(&report);
    assert_eq!(output, "old-server.lan (1 repo)\n");
}

#[test]
fn test_remotes_head_and_default_branch() {
    let mut env = TestEnv::new();
    env.create_repo("repo-tracked")
        .commit("file.txt", "hello")
        .add_remote("origin", "https://github.com/peap/tracked.git")
        .set_remote_head("origin", "main")
        .set_branch_upstream("master", "origin", "main")
        .build()
        .create_repo("repo-untracked-branch")
        .commit("file.txt", "hello")
        .add_remote("origin", "https://github.com/peap/untracked.git")
        .build()
        .create_repo("repo-detached")
        .commit("file.txt", "hello")
        .add_remote("origin", "https://github.com/peap/detached.git")
        .set_remote_head("origin", "master")
        .detach_head()
        .build();

    let opts = subcommands::remotes::RemotesOptions::default();
    let report = subcommands::remotes::execute(env.config(), opts).unwrap();
    let output = report_to_string(&report);

    assert!(output.contains("HEAD\tmaster -> origin/main"));
    assert!(output.contains(
        "origin\thttps://github.com/peap/tracked.git [HEAD: main]"
    ));
    assert!(output.contains("HEAD\tmaster (no upstream)"));
    assert!(output.contains("origin\thttps://github.com/peap/untracked.git\n"));
    assert!(output.contains("HEAD\t(detached at "));
    assert!(output.contains(
        "origin\thttps://github.com/peap/detached.git [HEAD: master]"
    ));
}
