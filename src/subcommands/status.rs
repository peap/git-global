//! The `status` subcommand: shows `git status -s` for all known repos with any
//! changes to the index or working directory.

use crate::config::Config;
use crate::errors::Result;
use crate::parallel::{default_parallelism, run_parallel};
use crate::repo::Repo;
use crate::report::Report;

/// Runs the `status` subcommand.
pub fn execute(mut config: Config) -> Result<Report> {
    let include_untracked = config.show_untracked;
    let repos = config.get_repos();
    let mut report = Report::new(&repos);
    report.pad_repo_output();

    let results = run_parallel(repos, default_parallelism(), move |repo| {
        repo.get_status_lines_with(
            git2::StatusShow::IndexAndWorkdir,
            include_untracked,
        )
    });

    for (path, lines) in results {
        let repo = Repo::new(path);
        for line in lines {
            report.add_repo_message(&repo, line);
        }
    }

    Ok(report)
}
