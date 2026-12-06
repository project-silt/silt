# Local, pinned upstream source and dependencies, with the Silt account/transport adapter.
ARG STOCKTENSOR_BASE=silt-stocktensor-worker:0bd6b69
ARG SILT_OPERATOR=silt-sdk:private-pq-v37
FROM ${SILT_OPERATOR} AS operator
FROM ${STOCKTENSOR_BASE}
COPY --from=operator /usr/local/bin/silt-wallet /usr/local/bin/silt-wallet
COPY --from=operator /usr/local/bin/silt-pq-rpc /usr/local/bin/silt-pq-rpc
COPY substrate/clients/*.py /opt/silt/clients/
COPY substrate/localnet/stocktensor_pq_worker.py substrate/localnet/stocktensor_pq_crypto.py substrate/localnet/stocktensor_worker.py substrate/localnet/stocktensor_grade_outbox.py /opt/silt/stocktensor/
ENV PYTHONPATH=/opt/silt/stocktensor:/opt/silt/clients:/stocktensor:/stocktensor/oracle_fixtures
# The Silt distribution's standard launch commands use the authenticated worker.
RUN printf '#!/bin/sh\nexec python /opt/silt/stocktensor/stocktensor_pq_worker.py mine "$@"\n' > /stocktensor/.venv/bin/stx-miner \
 && printf '#!/bin/sh\nexec python /opt/silt/stocktensor/stocktensor_pq_worker.py grade "$@"\n' > /stocktensor/.venv/bin/stx-validator \
 && chmod +x /stocktensor/.venv/bin/stx-miner /stocktensor/.venv/bin/stx-validator
ENTRYPOINT ["python", "/opt/silt/stocktensor/stocktensor_pq_worker.py"]
