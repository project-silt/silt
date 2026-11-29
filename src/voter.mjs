import {
  closeSync, fsyncSync, openSync, readFileSync, statSync, writeFileSync,
} from 'node:fs';
import { join } from 'node:path';
import { need, wireCopy } from './common.mjs';
import { publicAddress, signData } from './keys.mjs';

function flushDirectory(directory) {
  const fd = openSync(directory, 'r');
  try { fsyncSync(fd); } finally { closeSync(fd); }
}

// On a local filesystem, create exactly once. A torn/empty record fails closed.
// All processes using one key must use the same durable directory.
function rememberVote(directory, filename, blockId) {
  let fd;
  let creator = false;
  try {
    fd = openSync(join(directory, filename), 'wx+', 0o600);
    creator = true;
  } catch (error) {
    if (error.code !== 'EEXIST') throw error;
    fd = openSync(join(directory, filename), 'r+');
  }
  try {
    if (creator) writeFileSync(fd, blockId, 'utf8');
    else need(readFileSync(fd, 'utf8') === blockId, 'conflicting or incomplete vote record at this height');
    fsyncSync(fd);
    flushDirectory(directory);
  } finally { closeSync(fd); }
}

export class LocalVoter {
  #key;
  #directory;
  #now;
  #protocol;
  constructor(privateKey, directory, nowSeconds = () => Math.floor(Date.now() / 1000), protocol) {
    need(statSync(directory).isDirectory(), 'vote journal must be an existing directory');
    this.#key = privateKey;
    this.#directory = directory;
    this.#now = nowSeconds;
    this.#protocol = protocol;
  }
  get address() { return publicAddress(this.#key, this.#protocol); }
  vote(chain, proposal) {
    const block = wireCopy(proposal);
    need(this.#protocol === undefined || this.#protocol === chain.protocol, 'unexpected voter protocol');
    const who = publicAddress(this.#key, chain.protocol);
    need(Array.isArray(block.signers) && block.signers.includes(who), 'voter missing from roster');
    need(block.slot === chain.slotAt(this.#now()), 'voter signs only the current clock slot');
    const blockId = chain.check(block);
    if (block.kind === 'pos' && chain.state.launch.phase === 'pow') {
      // One transition vote across every candidate PoW fork and block height.
      rememberVote(this.#directory, [chain.id, who, 'handoff'].join('.'), blockId);
    }
    rememberVote(this.#directory, [chain.id, who, block.height, 'vote'].join('.'), blockId);
    return signData(this.#key, 'block-vote', blockId);
  }
}
