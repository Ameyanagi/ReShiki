//! What the browser editor's optional xTB worker runs: ordinary GFN2-xTB,
//! g-xTB and GFN-FF jobs on small molecules, on one thread.
use super::CalcTask;
use reshiki::qcdata::XtbMethod;
use reshiki_xtb_worker::browser::{MAX_ATOMS, MAX_HESSIAN_ATOMS};

/// The atom limit of `task` in this build.
pub(super) fn limit(task: CalcTask) -> usize {
    if cfg!(target_arch = "wasm32") {
        worker_limit(task)
    } else {
        task.limit()
    }
}

/// Why this build never runs `task` with `method`, if it does not.
pub(super) fn refusal(task: CalcTask, method: XtbMethod) -> Option<&'static str> {
    if cfg!(target_arch = "wasm32") {
        worker_refusal(task, method)
    } else {
        None
    }
}

/// Which xTB provider the page has installed: another number after each
/// change or removal. The desktop's engine never changes.
pub(super) fn provider() -> u64 {
    #[cfg(target_arch = "wasm32")]
    return crate::web::xtb_generation();
    #[cfg(not(target_arch = "wasm32"))]
    0
}

/// Whether a run can start: the page may have removed its provider while a
/// Run or Retry button still showed. The desktop's worker answers for itself.
pub(super) fn ready() -> bool {
    !cfg!(target_arch = "wasm32") || super::can_calculate()
}

/// Whether this build's cards and menus list `task`.
pub(in crate::app) fn offers(task: CalcTask) -> bool {
    refusal(task, XtbMethod::Gfn2Xtb).is_none()
}

fn worker_limit(task: CalcTask) -> usize {
    if task.frequencies() {
        MAX_HESSIAN_ATOMS
    } else {
        MAX_ATOMS
    }
}

fn worker_refusal(task: CalcTask, method: XtbMethod) -> Option<&'static str> {
    if task == CalcTask::Conformers {
        Some("Conformer searches run in the desktop app")
    } else if method == XtbMethod::Mlip {
        Some("ML potentials run in the desktop app")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_worker_runs_ordinary_xtb_jobs_within_its_limits() {
        for method in [XtbMethod::Gfn2Xtb, XtbMethod::GXtb, XtbMethod::GfnFf] {
            for (task, atoms) in [
                (CalcTask::Energy, MAX_ATOMS),
                (CalcTask::Optimize, MAX_ATOMS),
                (CalcTask::OptFreq, MAX_HESSIAN_ATOMS),
                (CalcTask::Frequencies, MAX_HESSIAN_ATOMS),
            ] {
                assert_eq!(worker_refusal(task, method), None);
                assert_eq!(worker_limit(task), atoms);
            }
            assert!(worker_refusal(CalcTask::Conformers, method).is_some());
        }
        assert!(worker_refusal(CalcTask::Energy, XtbMethod::Mlip).is_some());
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn the_desktop_keeps_every_task_and_its_own_limits() {
        for task in CalcTask::ALL {
            assert_eq!(refusal(task, XtbMethod::Mlip), None);
            assert_eq!(limit(task), task.limit());
        }
    }
}
