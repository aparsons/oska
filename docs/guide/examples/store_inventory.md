# Example: an inventory on std.store

A program that keeps typed records on disk, in `examples/store_inventory.osk`. It opens a store, writes records, takes a snapshot, then reads the records back with a query and a scan budget. The [std.store guide](../store.md) explains each call.

```oska file=store_inventory.osk
// SPDX-License-Identifier: Apache-2.0
// A small inventory on `std.store`. It keeps typed records in the directory
// `inventory` of the working directory, so a second run shows what the
// first run wrote.
//
// The store key seals every record. This demo writes the key in the source
// so that it runs anywhere. A real program takes it from the environment,
// for example `env.secret("INVENTORY_KEY").to_bytes()`, and never from
// source.
//
// The store gets a read capability and a write capability for the one
// directory `inventory`, and the signed checkpoint gets its own directory,
// `inventory-checkpoint`. `main` also holds a write capability for the
// working directory, only to create both on the first run.
// `oskac check` shows that authority.
use std.ed25519
use std.json
use std.store

struct Item { name: Untrusted<String>, qty: Int }

fn to_value(item: Item) -> json.Value {
    json.Value.Object(
        [
            json.Member(key: "name", value: json.Value.Text(item.name)),
            json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
        ],
    )
}

fn from_value(value: json.Value) -> Option<Item> {
    let name = value.text("name")?
    let qty = value.int("qty")?
    Some(Item(name: name, qty: qty))
}

fn show(
    io: Stdout,
    result: Result<List<store.Row<Item>>, store.StoreError>,
) -> Result<(), IoError> {
    match result {
        Ok(rows) => {
            for row in rows {
                io.println("  {row.key}: {row.value.name} x{row.value.qty}")?
            }
        }
        Err(e) => io.println(e.message())?
    }
    Ok(())
}

// The checkpoint is signed and kept in a second directory, so a copy of the
// store directory alone cannot be rolled back unseen. The demo seed is in
// the source for the same reason as the key.
fn checkpoint(fs: Fs) -> Option<store.CheckpointCapability> {
    let seed = Secret.new(
        Bytes.from_hex(
            "0707070707070707070707070707070707070707070707070707070707070707",
        ).unwrap_or(Bytes.new()),
    )
    let signer = ed25519.SigningKey.from_seed(seed)?
    let read = fs.read_only().restrict_to("inventory-checkpoint")
    let dir = fs.write_only().restrict_to("inventory-checkpoint")
    Some(store.CheckpointCapability.new(read, dir, signer))
}

fn work(
    io: Stdout,
    read: DirRead,
    dir: DirWrite,
    key: Secret<Bytes>,
    codec: store.Codec<Item>,
    cp: store.CheckpointCapability,
) -> Result<(), IoError> {
    match store.read_protected(read, key, codec, cp) {
        Ok(items) => {
            let n = items.len()
            io.println("before: {n} items")?
        }
        Err(e) => io.println(e.message())?
    }

    let opened = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var items = s
        let _ = items.put("pen", Item(name: "blue pen", qty: 12))
        let _ = items.put("pad", Item(name: "lined pad", qty: 3))
        let _ = items.put("ink", Item(name: "black ink", qty: 1))
        let _ = items.put("pad", Item(name: "lined pad", qty: 4))
        let _ = items.delete("ink")
        let _ = items.snapshot()
        items.len()
    })
    match opened {
        Ok(n) => io.println("wrote, {n} items left")?
        Err(e) => io.println(e.message())?
    }

    match store.read_protected(read, key, codec, cp) {
        Ok(items) => {
            let how = items.opened()
            io.println("opened from: {how}")?
            io.println("all items:")?
            show(io, items.scan(store.Query.all(), 100))?
            io.println("at least 5 in stock:")?
            show(io, items.scan(store.Query.all().int_ge(|i: Item| i.qty, 5), 100))?
            io.println("a budget of 1 row:")?
            show(io, items.scan(store.Query.all(), 1))?
        }
        Err(e) => io.println(e.message())?
    }
    Ok(())
}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {
    let root = fs.write_only().restrict_to(".")
    root.create_dir(Path.new("inventory"))?
    root.create_dir(Path.new("inventory-checkpoint"))?
    let read = fs.read_only().restrict_to("inventory")
    let dir = fs.write_only().restrict_to("inventory")
    let key = Secret.new("demo store key, not for real use".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
    match checkpoint(fs) {
        Some(cp) => work(io, read, dir, key, codec, cp)?
        None => io.println("no signing key")?
    }
    Ok(())
}
```

## What it can do

The store reaches one directory, `inventory`, through a read capability and a write capability. The signed checkpoint gets its own directory, `inventory-checkpoint`, in the same way (`checkpoint`). `main` also holds a write capability for the working directory. It uses that to create both directories on the first run. `oskac check` shows all of it:

```console cmd=check
fn to_value: pure
fn from_value: pure
fn show: Stdout (io)
fn checkpoint: Fs (fs)
  store_inventory.osk:62:16: Fs -> FsRead: read_only (bytes 2128..2142)
  store_inventory.osk:62:16: FsRead -> DirRead: restrict_to "inventory-checkpoint" (bytes 2128..2178)
  store_inventory.osk:63:15: Fs -> FsWrite: write_only (bytes 2193..2208)
  store_inventory.osk:63:15: FsWrite -> DirWrite: restrict_to "inventory-checkpoint" (bytes 2193..2244)
fn work: Stdout (io), DirRead (read), DirWrite (dir), CheckpointCapability (cp)
fn main: Stdout (io), Fs (fs)
  store_inventory.osk:115:16: Fs -> FsWrite: write_only (bytes 3921..3936)
  store_inventory.osk:115:16: FsWrite -> DirWrite: restrict_to "." (bytes 3921..3953)
  store_inventory.osk:118:16: Fs -> FsRead: read_only (bytes 4068..4082)
  store_inventory.osk:118:16: FsRead -> DirRead: restrict_to "inventory" (bytes 4068..4107)
  store_inventory.osk:119:15: Fs -> FsWrite: write_only (bytes 4122..4137)
  store_inventory.osk:119:15: FsWrite -> DirWrite: restrict_to "inventory" (bytes 4122..4162)
```

The store key is written in the source so that the demo runs anywhere. Do not do that in a real program. See [the store key](../store.md#the-store-key).

## Run it

```sh
oskac run examples/store_inventory.osk
```

The first run prints this:

```text
before: 0 items
wrote, 2 items left
opened from: snapshot
all items:
  pen: blue pen x12
  pad: lined pad x4
at least 5 in stock:
  pen: blue pen x12
a budget of 1 row:
store: scan over budget: 2 live records, budget 1
```

Run it again. The store keeps its records, so the second run starts with two items:

```text
before: 2 items
wrote, 2 items left
opened from: snapshot
all items:
  pen: blue pen x12
  pad: lined pad x4
at least 5 in stock:
  pen: blue pen x12
a budget of 1 row:
store: scan over budget: 2 live records, budget 1
```

The last line of each run is the scan budget at work: the store holds two live records, the budget is 1, so the scan fails and reads nothing.

`oskac run --interpret` and the native executable print the same text and leave the same files in `inventory`. A test checks this on every platform with a native backend.

Next: the [std.store guide](../store.md).
