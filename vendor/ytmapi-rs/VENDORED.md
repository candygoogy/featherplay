# Vendored: ytmapi-rs 0.3.3

The crate from crates.io, with its MIT licence from the
[upstream revision](https://github.com/nick42d/youtui/blob/8f47af2602bb826465424b3366324ba44a8c5d0d/LICENSE.txt).
The workspace selects it with `[patch.crates-io]`.
The crate's lockfile and changelog are omitted.

1. In `Cargo.toml`, remove `http2` from `[dependencies.reqwest]`'s features. The catalogue
   supplies its own HTTP/1.1 client, but Cargo combines features across the dependency
   graph. This one request linked h2 into the player and enabled HTTP/2 for other clients.
   The remaining features and the platform's TLS backend stay the same.

2. In `src/parse/search.rs`, a spelling hint only marks a filtered answer empty
   if no result shelf accompanies it. Keep the shelf for exact-match searches.

3. In `src/query/playlist/edit.rs`, emit each privacy change once in the same uppercase
   form as creation. The player's text edits do not set privacy.

When upstream makes HTTP/2 optional, remove the first patch and check the player's dependency
tree for h2 before comparing release sizes.
