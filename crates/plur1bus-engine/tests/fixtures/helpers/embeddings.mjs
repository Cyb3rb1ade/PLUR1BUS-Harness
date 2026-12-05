// Harness-owned offline embeddings. The 384-dimensional sign hash and flat
// vector match the Rust capture replay in tests/capture_pipeline_support.rs.
const dimensions = 384;
const scale = 1 / Math.sqrt(dimensions);

function hashedVector(text) {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index++) {
    hash = Math.imul(hash ^ text.charCodeAt(index), 0x01000193);
  }
  return Array.from({ length: dimensions }, (_, index) => hash >>> (index % 24) & 1 ? scale : -scale);
}

function embedder(vector) {
  const one = async text => vector(text);
  return {
    embed: one,
    embedPassage: one,
    embedQuery: one,
    embedBatch: async texts => texts.map(vector),
    shutdown: async () => {},
  };
}

export const hashEmbedder = () => embedder(hashedVector);
export const flatEmbedder = () => embedder(() => Array.from({ length: dimensions }, (_, index) => Number(index === 0)));
