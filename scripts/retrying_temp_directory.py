"""Bounded retries for Windows file locks during temporary directory cleanup."""

import tempfile
import time


class RetryingTemporaryDirectory(tempfile.TemporaryDirectory):
    """Remove a temporary directory once Windows releases files inside it."""

    def cleanup(self):
        deadline = time.monotonic() + 30
        delay = 0.05
        while True:
            try:
                super().cleanup()
                return
            except OSError as error:
                if getattr(error, "winerror", None) not in {5, 32, 33}:
                    raise
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    error.add_note("Temporary directory cleanup remained locked after 30 seconds.")
                    raise
                time.sleep(min(delay, remaining))
                delay = min(delay * 2, 0.25)
