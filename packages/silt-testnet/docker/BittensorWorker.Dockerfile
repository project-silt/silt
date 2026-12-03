FROM python:3.11-bookworm
RUN python -m pip install --no-cache-dir "bittensor==10.3.0" "bittensor-wallet==4.0.1"
