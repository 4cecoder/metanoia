"""Regenerate data/greek_toolkit.json with a directory of extracted release DBs."""
from collections import Counter, defaultdict
import json
from pathlib import Path
import sqlite3
import sys

data = Path(__file__).resolve().parents[1] / 'data'
deck = {c['id']: c['greek'] for c in json.loads((data/'greek_cards.json').read_text())}
glosses = dict(line.split(' ', 1) for line in """3588 the
2532 and, also
846 he, she, it, self
1722 in, among
4771 you (singular)
1473 I
2962 lord, master
1519 into, to
3756 not
3956 all, every
1510 I am
1909 on, upon
5207 son
1161 but, and, now
4314 toward, with
3754 that, because
3778 this
1537 out of, from
3004 I say
2316 God, god
575 away from
3361 not (often with commands)
935 king
1093 earth, land
3739 who, which
2474 Israel
4160 I do, make
2250 day
3708 I see
5613 as, like
3624 house, household
2992 people
1096 I become, happen
2596 down, according to
5495 hand
435 man, husband
1325 I give
3326 with, after
1063 for, because
2193 until
4172 city
1437 if, whenever
444 person, human being
3962 father
4383 face, presence
3056 word, message
1138 David
1223 through, because of
3686 name
1487 if
2424 Jesus
2192 I have
2443 so that
2064 I come, go
235 but, rather
5101 who? what?
5547 Christ, anointed one
5100 someone, something
3767 therefore, then
191 I hear
4183 much, many
4151 spirit, wind
2228 or, than""".splitlines())


def frequency(name, witness, title, note):
    db = Path(sys.argv[1]).resolve() / f'witness-grc-{witness}.db'
    counts = Counter()
    forms = defaultdict(Counter)
    total = 0
    with sqlite3.connect(db.as_uri()+'?mode=ro', uri=True) as conn:
        for key, surface in conn.execute('SELECT strongs,surface FROM tokens ORDER BY id'):
            total += 1
            if key in deck:
                counts[key] += 1
                forms[key][surface.lower()] += 1
    words = []
    for key, count in counts.most_common(50):
        words.append(dict(id=key, greek=deck[key], meaning=glosses[key[1:]], count=count,
                          forms=[s for s, n in forms[key].most_common(4)]))
    return dict(id=name, title=title, total=total, tagged=sum(counts.values()), note=note, words=words)


def article(name, hint, singular, plural, nouns, example, english):
    one, many = nouns.split('/')
    return dict(caseName=name, hint=hint, singular=singular.split(), plural=plural.split(),
                nounSingular=one, nounPlural=many, example=example, english=english)


articles = [
    article('Nominative', 'Who or what is the sentence about? Often the subject.', 'ὁ ἡ τό', 'οἱ αἱ τά',
            'ὁ λόγος/οἱ λόγοι', 'ὁ λόγος μένει', 'The word remains.'),
    article('Genitive', 'Whose? Try “of” to connect one noun to another.', 'τοῦ τῆς τοῦ', 'τῶν τῶν τῶν',
            'τοῦ λόγου/τῶν λόγων', 'ἡ φωνὴ τοῦ κυρίου', 'The voice of the Lord.'),
    article('Dative', 'To whom? For whom? Also look for ἐν (“in”) before it.', 'τῷ τῇ τῷ', 'τοῖς ταῖς τοῖς',
            'τῷ λόγῳ/τοῖς λόγοις', 'ἐν τῷ οἴκῳ', 'In the house.'),
    article('Accusative', 'What does the action affect? Often the direct object.', 'τόν τήν τό', 'τούς τάς τά',
            'τὸν λόγον/τοὺς λόγους', 'ἀκούω τὸν λόγον', 'I hear the word.'),
]

space = [dict(zip(('id','greek','meaning','phrase','english','hint'), line.split('|'))) for line in """over|ὑπέρ|above, beyond|ὑπὲρ τὸν οἶκον|above the house|Accusative here. With the genitive it can mean “on behalf of.”
under|ὑπό|under|ὑπὸ τὸ δένδρον|under the tree|Accusative here. With the genitive it can name who did something.
around|περί|around|περὶ τὴν πόλιν|around the city|Accusative here. With the genitive it often means “about” a topic.
in|ἐν|in|ἐν τῷ οἴκῳ|in the house|Dative. Picture a person already inside.
into|εἰς|into|εἰς τὸν οἶκον|into the house|Accusative. Picture someone crossing the threshold.
out|ἐκ|out of|ἐκ τοῦ οἴκου|out of the house|Genitive. The house is the starting point. Before a vowel ἐκ becomes ἐξ.
through|διά|through|διὰ τῆς πόλεως|through the city|Genitive here. With the accusative it often means “because of.”
beside|παρά|beside|παρὰ τῷ ποταμῷ|beside the river|Dative here. Picture someone standing on the bank.""".splitlines()]


def step(word, question, answers, why):
    choices = answers.split('|')
    i = (len(word) + len(question)) % 3
    return dict(word=word, question=question, choices=choices[-i:]+choices[:-i], correct=i, why=why)


def passage(title, greek, english, *steps):
    return dict(title=title, greek=greek, english=english, steps=steps)


parse = [
    passage('Find the pair · Genesis 1:1', 'τὸν οὐρανὸν καὶ τὴν γῆν', 'the heaven and the earth',
            step('καὶ', 'What does this connect?', 'Two things made|Two actions|Two times', 'καί often means “and.” Here it links heaven and earth. The accent changes before the next word.'),
            step('τὸν … τὴν', 'Why two forms of “the”?', 'Different grammatical genders|Different times|One is plural', 'οὐρανός is masculine and γῆ is feminine. Both are singular objects of “made.” Their case is accusative.')),
    passage('Follow the word · Practice', 'ὁ μαθητὴς ἀκούει τὸν λόγον', 'The disciple hears the word.',
            step('ὁ μαθητής', 'Who hears?', 'The disciple|The word|I do', 'The subject is in the nominative. Notice ὁ. The accent on μαθητής changes in a sentence.'),
            step('τὸν λόγον', 'What is heard?', 'The word|The disciple|A question', 'The action reaches the word. That is the direct object. Changing λόγος to λόγον is part of its declension, the pattern of noun endings.'),
            step('ἀκούει', 'Who does the ending point to?', 'He, she or it|We|I', 'Here -ει points to one person being described. Grammarians call that third person singular.')),
    passage('Unpack a verb · Practice', 'ἀκούω καὶ γράφω', 'I listen and I write.',
            step('ἀκούω', 'Which sounds like a report?', 'I listen|Listen!|To listen', 'Indicative means the speaker presents something as a statement or question. A command would use the imperative.'),
            step('γράφω', 'Who does the writing?', 'I do|Someone writes me|We do', 'The -ω ending here says “I.” The subject performs the action. That is active voice.'),
            step('ἀκούω καὶ γράφω', 'How are the actions shown?', 'In progress or habitual|Already finished|Still in the future', 'Present indicative can describe what happens now or regularly. καί joins two verbs here.')),
    passage('See a whole event · Genesis 1:1', 'ἐν ἀρχῇ ἐποίησεν ὁ Θεός', 'In the beginning God made…',
            step('ἐποίησεν', 'What happened?', 'He made|He will make|Make it!', 'Aorist presents the event as a whole. In the indicative it usually describes the past. It does not tell us how long creation took.'),
            step('ὁ Θεός', 'Why can the subject come last here?', 'Case marks its role|It is a command|It is plural', 'ὁ marks a masculine singular nominative here. English normally moves the subject before “made.”')),
    passage('Read the setting · John 1:1', 'ἐν ἀρχῇ ἦν ὁ λόγος', 'In the beginning was the Word.',
            step('ἐν ἀρχῇ', 'Which words set the scene?', 'In the beginning|The Word|Was', 'ἐν takes the dative. The tiny iota under ῇ helps you recognize this form.'),
            step('ἦν', 'What does the writer describe?', 'A continuing past state|A command|A future plan', 'ἦν is imperfect indicative of εἰμί, “I am.” Here it describes what was already true.')),
    passage('Give an instruction · Practice', 'γράψον τὸν λόγον', 'Write the word.',
            step('γράψον', 'Is someone reporting or requesting?', 'Giving an instruction|Reporting the past|Asking a question', 'Imperative means a command or request. This aorist imperative asks one person to do the task as a whole. Aorist does not always mean past.'),
            step('τὸν λόγον', 'What should be written?', 'The word|The writer|The time', 'τὸν and -ον point to the object here. The person being addressed is understood from the verb.')),
    passage('Who receives the action? · Practice', 'ὁ λόγος γράφεται', 'The word is being written.',
            step('ὁ λόγος', 'Does the subject do the writing?', 'No, it receives the action|Yes, it holds the pen|There is no subject', 'A subject can receive an action. Passive voice puts the thing affected in the spotlight.'),
            step('γράφεται', 'Which reading fits this subject?', 'It is being written|We wrote|I will write', 'The ending -εται can be middle or passive. A word being written makes the passive reading sensible here.')),
    passage('Look ahead · Practice', 'γράψω τὸν λόγον', 'I will write the word.',
            step('γράψω', 'What does the speaker promise to do?', 'Write later|Stop writing|Read aloud', 'In this promise γράψω is future active indicative. Compare γράφω, “I write.” A single form can have other readings in another sentence.')),
    passage('A result that stands · Practice', 'γέγραπται', 'It is written.',
            step('γέγραπται', 'What matters now?', 'The text stands written|The ink is still wet|The writer is about to start', 'The perfect often points to a present result of an earlier action. Here the text was written and still stands.')),
    passage('One small word · Practice', 'καὶ ἐγὼ ἀκούω', 'I too listen.',
            step('καὶ ἐγώ', 'Someone else listens. What do I add?', 'I do too|I stop|I never do', 'καί can focus attention on the next word. Here “I too” fits. Context can also suggest “even” or “and.”')),
]

result = dict(articles=articles, space=space, parse=parse, frequency=[
    frequency('gnt','rp2018','Greek New Testament','RP2018. Forms in this index omit accents. Counts group forms by Strong’s number.'),
    frequency('lxx','swete','Septuagint','Swete OCR. Tags are approximate and incomplete. Unmatched tokens still count toward the total.'),
])
(data/'greek_toolkit.json').write_text(json.dumps(result, ensure_ascii=False, indent=2)+'\n')
