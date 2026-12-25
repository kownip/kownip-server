.PHONY: setup test p0 collect
# The suite is told where the engine is: make test VOD_SRC=<folder of the vod crate>
setup:
	uv sync --extra browser
test:
	uv run pytest regression --vod-src "$(VOD_SRC)"
p0:
	uv run pytest regression -m p0 --vod-src "$(VOD_SRC)"
collect:
	uv run pytest regression --collect-only -q
