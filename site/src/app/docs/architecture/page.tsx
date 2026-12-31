import Link from "next/link";
import { Commands, Guide, repository, Topic } from "../guide";

export const metadata = { title: "Reader architecture · Metanoia" };

export default function Architecture() {
  return (
    <Guide
      title="Inside the reader"
      intro="The desktop and Android readers share a Rust core. Follow a search to see where the interface, state and local library meet."
    >
      <Topic title="1. The interface sends an action">
        <p>
          Desktop draws the reader with egui and wgpu. On Android, Kotlin and
          Jetpack Compose send actions through the Java Native Interface (JNI).
          Look in <code>rust/apps/metanoia-jni</code> for the bridge between
          Kotlin and Rust.
        </p>
      </Topic>
      <Topic title="2. Rust searches the library">
        <p>
          In <code>rust/app</code>, the state reducer records the query and
          requests a search. The runtime sends database work to a worker so the
          interface can keep responding. The{" "}
          <Link href="/docs/database">local index</Link> keeps searches
          available offline.
        </p>
      </Topic>
      <Topic title="3. The reader displays matches">
        <p>
          The runtime feeds results back to the reducer. On Android the bridge
          wakes Kotlin, which polls for updates and reads a fresh snapshot.
          Compose renders the updated list.
        </p>
      </Topic>
      <Topic title="Check a change">
        <p>
          From the repository root, run the tests for the state, runtime and
          Android bridge.
        </p>
        <Commands>{`cd rust
cargo test -p metanoia-state -p metanoia-runtime -p metanoia-jni`}</Commands>
        <p>
          <Link href="/onboarding#build">Build the reader</Link> or explore the{" "}
          <a href={repository + "/blob/master/docs/DEVELOPMENT.md"}>
            developer guide
          </a>
          .
        </p>
      </Topic>
    </Guide>
  );
}
