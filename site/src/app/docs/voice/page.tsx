import { Guide, repository, Topic } from "../guide";

export const metadata = { title: "Narration and voice packs · Metanoia" };

export default function Voice() {
  return (
    <Guide
      title="Listen to a passage"
      intro="Start with a verse you know. Check the voice and volume, then let the reader continue through the chapter."
    >
      <Topic title="On Android">
        <p>
          Install the APK from the{" "}
          <a href={repository + "/releases/tag/2026.12.13"}>Android release</a>.
          Open a chapter and tap the headphones. The optional voice packs appear
          alongside the APK on the release page.
        </p>
        <p>
          In builds with a <strong>Narration Engine</strong> selector, choose{" "}
          <strong>System TTS</strong> to use the phone’s speech engine. If a
          custom voice takes too long to begin, try the same passage with System
          TTS.
        </p>
        <p>
          For a personal narrator, select <strong>Custom Qwen3</strong>. Choose
          a voice under Narrators and use <strong>Audition Narrator</strong> for
          a short sample before starting a longer reading.
        </p>
      </Topic>
      <Topic title="On desktop">
        <p>
          Open <strong>Voice</strong> and test a narrator. Right-click a verse
          and choose <strong>Play this verse</strong> for one verse or{" "}
          <strong>Play from here</strong> to keep listening.
        </p>
      </Topic>
      <Topic title="Set up speech on Gentoo">
        <p>
          In the December 25 build, open{" "}
          <strong>Voice → Narrate → Install speech models</strong>. A fresh
          installation needs 884 MB. The button disappears once the files are in
          place.
        </p>
        <p>
          Under <strong>Voice → Voice packs</strong>, select{" "}
          <strong>Download &amp; install</strong>. Packs add narrators and
          require the speech models. The December 1 Linux archive predates these
          controls.
        </p>
        <a
          href={repository + "/blob/master/docs/LINUX.md#record-your-own-voice"}
        >
          Record your own voice on Gentoo →
        </a>
      </Topic>
    </Guide>
  );
}
