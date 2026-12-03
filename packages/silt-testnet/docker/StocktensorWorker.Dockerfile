# Build with the pinned stocktensor/stocktensor-subnet checkout as context.
FROM python:3.12-slim-bookworm@sha256:44cf1793efa7c7a476bb0f2cff81443f4a072c90c1cb127e2924933daa3e8c64 AS worker
WORKDIR /stocktensor
COPY pyproject.toml uv.lock ./
RUN pip install --disable-pip-version-check --no-cache-dir uv==0.11.8 && \
    uv sync --locked --no-dev --no-install-project --no-build --no-cache
COPY neurons ./neurons
COPY stocktensor ./stocktensor
COPY tests/fakes.py ./oracle_fixtures/fakes.py
COPY LICENSE ./
ENV PATH="/stocktensor/.venv/bin:$PATH" PYTHONPATH="/stocktensor:/stocktensor/oracle_fixtures" PYTHONDONTWRITEBYTECODE=1
ENTRYPOINT ["python", "/driver.py"]

FROM worker AS tests
COPY tests ./tests
RUN uv sync --locked --no-install-project --no-build --no-cache
ENTRYPOINT ["python", "-m", "pytest", "-q", "-p", "no:cacheprovider"]

FROM worker AS release
