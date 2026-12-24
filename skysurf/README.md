# SkySurf

A voice agent for Android. You talk to the phone, and it reads the screen and does the tapping, with Gemini deciding what to press.

I built it with Claude Code for a Forked Lab video, to see how close a phone app could get to OpenAI Skydive, which only runs on a computer:
[I Used Claude Code to Build My Own OpenAI Skydive for Android](https://youtu.be/Z3JEAhzbfSk)

## Read this first

This is an experiment, not a finished product.

- It has been tested on one phone, a Samsung Galaxy A55. On other phones some things will not work.
- It gets full control of the screen. It can open any app and press any button, and it still makes mistakes.
- There is no APK here on purpose. If you want to try it, read the code, build it yourself, and use a spare phone, not the one with your bank and your accounts on it.
- You use it at your own risk. I can't offer support.

## What it does

- Short commands run on the phone itself, with no AI involved: volume, brightness, flashlight, screenshot, timer, alarm, lock, open an app, scroll, back, home.
- Anything longer goes to Gemini: "open Google Flights and find a flight from Berlin to Rome on Friday", "open my notes and write down buy flour".
- It reads new notifications out loud and can answer a message, after reading the answer back and hearing a yes.
- Game mode: left, right, up and down as swipes, with the four words learned from your own voice so they react fast.
- It remembers how a task was done and reuses the steps next time.
- English only.

## What leaves the phone

While a command for Gemini is running, the app sends these to the Google Gemini API, with your own API key:

- the words you said,
- the list of things on the screen: labels and text of the app in front, so also any messages, names or numbers that are visible,
- a screenshot, when the screen has too few labels to work from (games, photos, maps),
- notes it saved earlier that fit the request.

The content of password fields is left out of that list. A screenshot shows whatever is visible on the screen at that moment.

Speech is turned into text by Android's own speech recognizer. If the phone has no on-device recognizer for English, Android may send the audio to the recognizer's provider.

Stored on the phone, in the app's private folder: the API key (encrypted with the Android Keystore), the notes, a log of your commands with timings, and the voice samples for the game words. Nothing is sent anywhere else, and there is no analytics.

## Safety checks, and their limits

What is built in:

- Before pressing a button labelled send, pay, buy, delete, call, share, install or similar, the phone asks and waits for a yes. This check runs on the phone, not in the prompt.
- It never types into a password field.
- It only opens `http` and `https` addresses.
- Saying "stop" or touching the screen stops it at once.
- On a locked phone it only does harmless things: flashlight, volume, time, battery.
- A task ends after 30 steps.

What is not covered:

- The check on risky buttons goes by the button's label and knows English labels only. A phone or app in another language, or a button with only an icon, gets no question.
- Web pages, messages and ads can contain text written to trick an AI. The prompt tells Gemini to treat everything on the screen as content, but that is not a guarantee.
- It obeys any voice the microphone picks up, including other people and audio from a speaker.
- Gemini can simply misread a screen and press the wrong thing.

## Build and install

You need Android Studio or JDK 17+ with the Android SDK (API 35), a phone with Android 11 or newer and USB debugging on, and a Gemini API key. You pay Google for what the app uses.

```
./gradlew assembleDemo
adb install app/build/outputs/apk/demo/app-demo.apk
```

`demo` is the build to use: full speed, with the test hook below. `debug` is the same but slower, and `release` has no test hook and needs your own signing key.

Then open SkySurf on the phone and go through the setup list:

1. Allow the microphone.
2. Turn on screen control (Settings, Accessibility, Installed apps, Skysurf).
3. Turn on notification access, if you want it to read messages.
4. Paste your API key and save it.
5. Tap the SkySurf dot that now sits on top of the screen, and talk.

## How it works

| File | Job |
|---|---|
| `Voice.kt`, `Mic.kt` | Microphone, speech recognizer, talking back |
| `core/Ears.kt` | Decides when a sentence is finished |
| `core/Commands.kt` | The short commands the phone does by itself |
| `core/Words.kt` | The four game words, matched by sound |
| `Eyes.kt`, `core/Screen.kt` | Reads the screen as a numbered list of buttons and fields |
| `Prompts.kt`, `Brain.kt` | The prompt and the streaming call to Gemini |
| `core/Protocol.kt` | One line from Gemini is one action |
| `Agent.kt` | The loop: screen to Gemini, actions back, repeat until done |
| `Hands.kt` | Taps, swipes and typing through the accessibility service |
| `core/Risk.kt` | The check before risky buttons |
| `Phone.kt`, `Inbox.kt` | Volume, light, timers, notifications |
| `Overlay.kt` | The bar and pointer drawn over other apps |

The speed comes from three things: the screen goes to Gemini as text instead of a picture, Gemini answers with one action per line and the first line runs while the rest is still being written, and the simple commands skip Gemini completely.

Tests for everything in `core/` run without a phone:

```
./gradlew testDebugUnitTest
```

Test builds also take typed commands from a computer, so you can try things without talking:

```
adb shell am broadcast -n com.forkedlab.skysurf/.TestReceiver --es say "'open the calculator'"
```

## Known limits

- Some commands expect Samsung's apps and labels (Samsung Notes, the camera's "Take picture" button, the side button setup).
- Links open in Chrome.
- The prompt has a ready recipe for Google Flights, because that was the demo in the video. Other sites work less smoothly.
- The model names in `Config.kt` are the Gemini models from December 2026 (`gemini-2.5-pro` and `gemini-2.5-flash`).

## Credits and licence

Some ideas come from two open source projects. From [Freefall](https://github.com/walidboulanouar/freefall): one action per line, running the first action while the rest is still being written, and checking a button again right before pressing it. From [Joyride](https://github.com/fundotinc/joyride): how to draw a pointer over other apps and send gestures on a normal, unrooted phone. The code here is my own.

MIT licence, see [LICENSE](LICENSE).

OpenAI and Skydive are trademarks of OpenAI. Gemini is a trademark of Google. Android, Chrome and Google Flights belong to Google, Samsung and Galaxy to Samsung. This project is not affiliated with or endorsed by any of them.
