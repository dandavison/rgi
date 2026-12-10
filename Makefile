test:
	uv run pytest

publish:
	gh workflow run publish.yml --ref main
        
.PHONY: test publish
