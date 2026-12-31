import Link from "next/link";
import {
  Commands,
  contentArchive,
  Guide,
  repository,
  Topic,
} from "../docs/guide";

export const metadata = { title: "Get started · Metanoia" };

export default function Onboarding() {
  return (
    <Guide
      title="Get started"
      intro="Open a passage, compare two editions and save a question to come back to tomorrow."
    >
      <Topic title="Install the reader">
        <p>
          Choose your device from the{" "}
          <a href={repository + "#download-metanoia"}>download table</a>. On
          Android, install the APK first. On Windows, extract the whole ZIP
          before opening the app. On Mac, move the unzipped app to Applications.
        </p>
        <p>
          For Linux, follow the{" "}
          <a href={repository + "/blob/master/docs/LINUX.md"}>
            first launch instructions
          </a>{" "}
          for your archive. You can start reading before downloading any voice
          packs.
        </p>
      </Topic>
      <Topic title="Read John 1">
        <p>
          Type <strong>Jn 1:1</strong> in Go to on desktop. On Android, tap the
          book name and choose John, then chapter 1. Turn on{" "}
          <strong>Parallel</strong> and find the three appearances of{" "}
          <span lang="grc">λόγος</span> in the first verse. Look across to the
          English text each time.
        </p>
        <p>
          Right-click verse 5 on desktop or tap it on Android. Save a note
          asking where else John mentions light. Try searching for{" "}
          <em>light</em> in English and compare John 8:12.
        </p>
        <Link href="/docs/voice">Listen to the chapter →</Link>
      </Topic>
      <Topic title="Build from source" id="build">
        <p>
          For development, install stable Rust with rustup. Check the{" "}
          <a href={repository + "/blob/master/docs/DEVELOPMENT.md"}>
            platform dependencies
          </a>{" "}
          and download the <a href={contentArchive}>content archive</a>. The
          commands below assume the ZIP is in your Downloads folder.
        </p>
        <Commands>{`git clone https://github.com/4cecoder/metanoia.git
cd metanoia/rust
cargo mh status
cargo test --workspace`}</Commands>
        <h3 className="text-lg font-semibold">Desktop</h3>
        <p>
          Extract the databases so that <code>core.db</code> sits directly
          inside <code>target/content</code>. Use a dedicated test profile to
          keep your personal notes separate.
        </p>
        <Commands>{`mkdir -p target/content target/dev-profile
unzip ~/Downloads/metanoia-content-2026.12.31.6.zip -d target/content
cargo app --data-dir target/dev-profile`}</Commands>
        <h3 className="text-lg font-semibold">Android · ARM64</h3>
        <p>
          Use JDK 21, Android SDK platform 35 and the Android NDK. Starting in{" "}
          <code>rust/</code>, build the shared library before assembling the
          APK. The staging script replaces the generated content directory under
          Android assets.
        </p>
        <Commands>{`rustup target add aarch64-linux-android
cargo install cargo-ndk
cargo ndk -t arm64-v8a -o ../mobile/app/src/main/jniLibs build --release -p metanoia-jni
cd ../mobile
bash scripts/stage-content.sh ~/Downloads/metanoia-content-2026.12.31.6.zip
./gradlew testDebugUnitTest assembleDebug`}</Commands>
        <Link href="/docs/architecture">Explore the Rust core →</Link>
      </Topic>
    </Guide>
  );
}
