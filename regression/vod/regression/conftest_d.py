"""Group D (byte baseline) options.

This file is a plugin, not a conftest: pytest only auto-loads files named
``conftest.py``.  Load it explicitly with::

    uv run pytest regression/test_d_baseline.py -p regression.conftest_d --capture-baseline

The tests also read the options defensively, so a plain run without this
plugin compares against the committed baseline.  To make ``--capture-baseline``
and ``--raw-baseline`` available without ``-p``, the lead adds this one line to
``regression/conftest.py``::

    pytest_plugins = ["regression.conftest_d"]

(or the two ``group.addoption`` calls from :func:`pytest_addoption`).
"""

from __future__ import annotations


def pytest_addoption(parser) -> None:
    group = parser.getgroup("vod")
    group.addoption(
        "--capture-baseline",
        action="store_true",
        default=False,
        help="rewrite baselines/regression-<grammar>.json and its bodies from the running server",
    )
    group.addoption(
        "--raw-baseline",
        action="store_true",
        default=False,
        help="compare raw manifest bytes instead of normalised manifest bytes",
    )
