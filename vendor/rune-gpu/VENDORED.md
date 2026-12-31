# Vendored: rune-gpu at Rune cf16c6a

This is `crates/rune-gpu` of https://github.com/anomalyco/rune at the revision the player pins.
The workspace `Cargo.toml` swaps it in with `[patch."https://github.com/anomalyco/rune"]`. It's
under the MIT licence, as upstream.

Left out: the tests (`tests/`, `*_tests.rs`, `tests.rs`) and the iOS shader archives, which
none of our builds read. The macOS archives stay, since CI builds for macOS. `Cargo.toml` is
upstream's (`Cargo.toml.orig`) with the workspace's values written out, its other Rune crates
taken from the same revision, `publish = false`, and warnings allowed, as Cargo does for a
dependency.

## The changes

1. On AMD cards the pictures are shown through a Direct3D 11 device
   (`src/dx12/swapchain/d3d11_present.rs`). Once a D3D12 device has drawn and presented three
   pictures, a thread of AMD's driver (`amdxc64.dll`) polls without rest and holds 0.5 to 1 core
   for as long as the device lives, also when nothing moves. A D3D12 device that never presents
   stays quiet. So D3D12 draws into one shared picture, and a D3D11 device on the same card owns
   the swap chain, copies what changed and presents it. Two shared fences order them on the GPU.
   `swapchain.rs`, `swapchain/policy.rs`, `device/mod.rs`, `sync/` and `exports/surface.rs` hold
   the few lines that call it.

   D3D11 creates the shared picture and D3D12 opens it. The other way round, AMD's driver can
   count the picture twice against the process and keep one count after both devices are gone.
   Each resize or return from the tray then adds another picture to Task Manager's figure.
   A driver that can't share the picture from D3D11 with the required flags still gets the
   D3D12-created picture. The fences and Rune's separate drag-resize targets are unchanged.

   Other makers' cards, the software adapter, and Linux and macOS go upstream's way. So does a
   card whose D3D11 device lacks shared fences, the removal event or multithread protection.

   When anything about presenting through D3D11 fails, or the D3D11 device is lost, the D3D12
   device is removed for real (`ID3D12Device5::RemoveDevice`). Rune's host already answers a lost
   device in every state: it wakes, makes a new device and new surfaces, and draws everything
   again. From then on every new device in the process presents by itself. A device keeps its way
   for as long as it lives. All devices on one card are lost together, and a sleeping thread for
   each (`d3d11-removed`) tells its owner, also in a window at rest. It lets go of the device first,
   for Windows refuses a new one while anything holds the old.

   A picture counts as done only if D3D11 copied it: the fence of a lost device reads as its
   maximum, which lets waits through, so `Dx12Fence::reached` checks the fence and the D3D11 device
   as well. A driver reset that starts with D3D12 doesn't count against D3D11 once it has shown 60
   pictures.

   `RUNE_D3D11_PRESENT=0` turns it off and `1` turns it on for every adapter. To try the way back,
   `fail:N` breaks the Nth present of each surface, `lose:N` loses the D3D11 device right after it
   with the copy still queued, and `max:N` lets D3D12 go on without the copy.

2. On Windows `build.rs` deflates the two large archives of precompiled Direct3D 12 shaders, each
   shader by itself, and `builtin_dxbc/mod.rs` inflates a shader when a pipeline first asks for
   it. The exe is 1.05 MB smaller. The archives in the repository and the tables stay upstream's.
   No lock is held while a shader is inflated, for the reason below.

3. On Windows a frame doesn't wait for Rune's pipeline worker (`CompileTurn` in
   `src/dx12/pipeline/pso.rs`). Direct3D 12 pipelines are compiled one at a time in the whole
   process, or a system library can crash. Right after the first picture a worker below normal
   priority compiles about 13 of them, while the first frames need a few small ones of their own.
   On a busy PC Windows can leave that worker without a processor while it holds the lock, and the
   window then stood still for up to three seconds. Now a thread below normal is lifted to normal
   until it lets go of the lock, and it starts no pipeline while a frame has some to make.

The test for the first needs a graphics card, and the vendored crate isn't part of the workspace,
so CI runs neither: `cargo test -p rune-gpu --test d3d11_present` and, for the other two,
`cargo test -p rune-gpu --test waits`.

## When to drop it

When Rune presents this way itself, or when AMD's driver no longer polls. To check a new driver or
Rune revision, start the player with `RUNE_D3D11_PRESENT=0`, let it draw a few pictures, and look
at the processor time of an idle window. If it's near zero, remove the `[patch]` entry and this
folder. Until then a new Rune revision needs this folder copied from it again, with the changes on
top. The second and third change go with the folder, so weigh them then: the third is still needed as
long as Rune's pinned pipelines are compiled below normal priority under the lock that frames take.
