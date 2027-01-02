# A note from the human co-author

(Fun fact: this file is the only one in this whole repo written by a human. Well, almost: Claude translated it into English,
faithfully I must say, checked the facts, and slipped in a few paragraphs :)).

## Who I am

A human, a software developer in C/C++/Rust, on embedded systems with functional safety. For now at least: apparently that
won't last. The rest is not very interesting as far as this project is concerned.

## Why this project

For two reasons:

- I settled near Munich, and I would really have liked to have this tool before I found my home.
- I wanted to try agentic AI on a real project, a useful one if possible.

## I wish I had had this tool

### The background

I had to move near Munich in early 2023, and for that I hired an estate agent, who found me a flat in the surrounding
countryside, north-east of Munich.

I knew perfectly well that Munich's airport lies north of the city, and that it is a very busy one. The flat would be some
20 km away as the crow flies, so I had to be careful. I checked the paths of the aircraft on Flightradar24 several times:
from what I could see, they did not fly over that area. I even looked at the noise exposure map provided by the State of
Bavaria, and it reassured me (in fact I had misread it, more on that below).

So, I thought, the place might not be convenient, but at least it would be quiet. And indeed, when I visited, I noticed how
calm the surroundings were. The weekend after, I went back with a book and stayed there a whole afternoon. The place was
definitely quiet.

So, under pressure from the landlord and the agent, the housing market around Munich being what it is (in case you don't
know: **very** tight), I signed the lease.

Three months later I moved in, and you can guess the rest: the area is in fact very often flown over by bursts of aircraft
taking off from the airport. I took it all the harder because my move coincided with the first days of fine weather, and open
windows let you really *enjoy* each pass.

### "What are you complaining about? Of course you get aircraft overhead 20 km from a big airport!"

Well, no: it is not automatic, even at 10 km. Take Erding, a sizeable town about that far from the airport: it is barely
affected. Berglern, about as far away, gets some 200 noisy aircraft a day, by our own map of July 2026. Getting closer to an
airport "only" increases the risk of being flown over.

![Passes a day around Erding and Berglern: Erding in a pale area, Berglern in the dark band along the axis of the runways](erding-berglern.jpg)

*Aircraft heard a day (50 dB(A) or more) in July 2026, by overflight24: Berglern in the dark band, over 100 a day; Erding in the
pale hole, under 5. Base map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors, tiles
[OSM Germany](https://www.openstreetmap.de).*

Besides, when you work in the north of Munich, unless you accept a really painful daily commute, you soon find yourself
"dangerously" close to the airport.

And I thought I had done my due diligence! But I had ignored a very important fact: the paths of the aircraft can change from
one day to the next.

Indeed, aircraft take off into the wind. The worst part is that I knew it, and I even knew why: you would rather not stall on
take-off and crash. What keeps an aircraft in the air is its speed relative to the air, and a headwind provides part of it for
free: the aircraft lifts off at a lower speed over the ground, and on less runway. Except that I failed to connect this
technical fact to a practical side of my life: one day without aircraft overhead does not mean the next will be the same.

### "Surely there were official noise maps, weren't there?"

Absolutely, here it is:

![Official noise map of Munich airport: coloured bands along the two runways, with arms to the north and to the south](bavaria-2017.jpg)

*Aircraft noise around Munich airport (Lden), official map of 2017, computed from the traffic of 2015. Data source:
Bayerisches Landesamt für Umwelt, [www.lfu.bayern.de](https://www.lfu.bayern.de),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/); colours blended with the base map and legend redrawn by us. Base map
© [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors.*

(There is a more recent map, published at the end of 2022, but it is
[computed from 2021](https://www.lfu.bayern.de/umweltdaten/geodatendienste/index_detail.htm?id=f6e2a384-7e4d-395c-8b6b-da17b4a4e340&profil=WMS),
in the middle of Covid, with about 37 % of the flights of 2019.)

This map is not an initiative of Bavaria: it is a European obligation. Since 2002,
[a directive](https://eur-lex.europa.eu/eli/dir/2002/49/oj) (2002/49/EC) has required the Member States to map, every five years,
the noise of major roads, major railways, large cities and airports with more than 50,000 movements a year, and to make these
maps public. It imposes two indicators, and the level from which the noise must be reported for each: the Lden, from 55 dB, and
the Lnight, for the night alone, from 50 dB. The map above is that of the Lden. But the directive sets no limit: each country
remains free to decide what is too noisy.

There is a lot to say about this map.

First, as I mentioned above, I misread it. Without really thinking about it, I told myself that if my future flat was not
in a coloured area (or better still, if it was a good distance from the nearest one), there would be no nuisance. But that is not
at all what this map says!

Careful, this is going to get technical, but it matters: this map shows the area where the Lden is above 55 dBA.

- The **dBA** measures noise as the ear hears it: very low and very high sounds count for less. The scale is misleading:
  +10 dBA is ten times the sound energy, but it is heard as roughly twice as loud.
- The **Lden** (*day-evening-night*) sums up all the noise of a year in a single figure. It is an average in which the aircraft
  of the evening count as if they were 5 dB louder, and those of the night 10 dB louder, because they disturb more.

Notice that this indicator no longer describes a "neutral" physical reality, but an annoyance: people are deemed more likely to
be disturbed at certain hours of the day (and all the more so of the night). But that is already taking a side, as it is every
time one moves away from a purely physical model. The 10 dB of the night first came from [the intuition of American
experts](https://eprintspublications.npl.co.uk/819/1/cmam4.pdf), from the 1950s to the 1970s; [a study around
Amsterdam](https://doi.org/10.1121/1.429396) rather proved them right, in 2000. As for the 5 dB of the evening, Europe itself
[acknowledged in
2002](https://www.bruitparif.fr/elements%20communs/2002-02-20%20-%20Position%20paper%20on%20dose%20response%20relationships%20between%20transportation%20noise%20and%20annoyance%20-%20European%20Commission.pdf)
that the data did not allow a conclusion. And the hours change from one country to another: on this map the night begins at
22:00, in our tool at 23:00. There is a good reason for all this vagueness, which we will come back to.

It is important to note that what is not drawn is not necessarily "quiet" (nor "noisy", for that matter): that was my mistake. It
is just not "in scope". And the map is an average: there is no telling whether a given area is "moderately" noisy all year round,
or very noisy and very quiet by turns, and in what proportions.

Where does this threshold of 55 dB come from? Claude found no explanation in the directive. Personally, I have a rather
down-to-earth one. Aviation creates a conflict of interest between several groups of people in society (and one can belong to
several of them at once):

- Travellers want affordable aviation close to the large urban centres.
- Business has every interest in playing down the nuisance, because dealing with it is expensive (R&D on engines, various
  penalties, funding of home insulation schemes, etc.).
- Residents want to enjoy the place where they live in peace: it is in their interest to overstate their annoyance, to obtain
  compensation or restrictions on the traffic.

In other words, the subject is sensitive and the sums at stake are large: the airlines alone expect
[1,165 billion dollars of revenue](https://www.iata.org/en/pressroom/2026-releases/06-07-middle-east-disruptions-high-fuel-prices-halve-airline-industry-profitability/)
in 2026. On the other side, about
[30 million people](https://www.icao.int/sites/default/files/Meetings/a42/Documents/WP/wp_024_en.pdf) were living with more than
55 dB of aircraft noise around 320 of the world's airports in 2025, by the estimate of the International Civil Aviation
Organization.

So why 55 dB? Because (once again, in my opinion) it is very hard for anyone to deny how unpleasant the aircraft noise hiding
behind that figure is. Below it, apparently, things are less clear (well, not quite: since 2018 the WHO has
[recommended](https://www.who.int/europe/publications/i/item/9789289053563) staying below 45 dB, but it seems that, here in
Europe, we did not get the memo, even though it was written by the WHO's own European office). And since they are less clear,
the simplest way to deal with the problem is for it not to appear at all.

In any case, the aircraft flying over my head are not on the map: they do not exist, so all is well.

### "Oh I see, you are a political activist: the nice residents, the wicked aviation lobbyists..."

Absolutely. "'Tis the finaaaal struuuuggle", etc. Well no, wrong guess. There is absolutely no political agenda in this project, at
least not in the usual sense.

To me, humans are thwarted nomads: they want to travel, and even if it raises serious challenges, aviation is a small miracle
that answers this deep aspiration. Besides, let us be clear, aviation is one of the few engines of growth we have left here in
the old world, and I would not want to take part in sabotaging it, even if I could.

On the other side, I do not particularly pity the residents, and I am one of them. Some are no doubt truly stuck, and moving is
neither easy nor cheap, as I know from experience. Still, serfdom has been abolished more or less everywhere, and Soviet-style
internal passports are not in force in many parts of the globe: in principle, we choose where we live. But to choose freely, one
still has to know. I must admit, however, that the residents do not fight on equal terms: they depend on the industry and on the
public authorities for their arguments.

If I have any political indignation, it does not lie here, but rather in the way the European directive deals with the subject:
disclose what is indisputable, omit without a sound ;) what is not. Now that is a political choice, and I find it an insult to the
intelligence of citizens, whose enlightened judgement is supposed to be precisely the foundation of our free and democratic
societies. So there it is, my political alignment: information and knowledge must circulate freely, in a society that values
education.

## And now you understand the motivation behind this project

It is about letting citizens decide with full knowledge of the facts. Information must circulate.

I am not saying that everything should be published without discernment, but if the information does not harm the common good,
then yes, the data must be available, if need be with warnings, disclaimers, notices, etc. In truth, a publication is rarely
neutral. For example, I chose a gradient from green at 30 dBA to red at 45 dBA, then from red to purple above. This choice is
*not* neutral, and it can influence the reader. That is why there is [a key to the colours](COLOURS.md). There are probably
other choices, some of them entirely unconscious, that could influence how the data are read: there is no escaping it. I am not
even sure that Claude itself escaped it ;)

This is why I wanted this project: so that anyone with a computer and a little patience can make their own map, as they wish,
when they wish.

Of course, the map we produce is not perfect, but we took as much care as we could to bring it as close to reality as possible.
For example, we follow the path that each aircraft really flew, whereas the official map is
[computed](https://www.lfu.bayern.de/laerm/eg_umgebungslaermrichtlinie/ergebnisse/index.htm) from flight routes and from the
number and the types of the aircraft over a year. We even know which way ours is wrong: it is usually too low, by a few decibels.
There would be a lot to say about that too, maybe some other time ;)

That said, however close to reality it may be, none of this is certified. Do not imagine using this work to attack anyone: that
was never the point anyway.

## So, with such a tool, would I have signed?

First I would have had to know that it existed, but supposing I did, well... I would have been very careful, and I would have
wanted to see what a noisy day looks like. And that is just what it can show: one map for each direction of the runways, and
even a map of a single day. I would have seen at a glance what my afternoon with a book could not show me.

And most probably, I would not have signed :)

## A final note about generative AI

In principle, everything this project uses has been freely available since 2023, or had an equivalent that was (and even before
that, substitutes could have been found). So why only now?

The problem here is not the data (we have them all), nor the method (Doc 29, freely available, gives it to us): it is
*implementing* the method. Doc 29 is hundreds of pages long, full of specialised concepts of acoustics, flight mechanics and
meteorology, and of advanced formulas: in short, a lot of work for an amateur volunteer, alone in front of a screen. And that is
before writing the first line of code. I asked Claude how long such a tool would reasonably have taken someone with my background:
about 2,500 hours. That is more than a year of full-time work (at full concentration!): simply out of the question (and even then,
I think Claude holds me in too high esteem!).

This project is a little more than the result of a single prompt like "Hey Claude! Make me an app that says where planes are noisy
pls lol" (although I have not tried; for all I know, the result would be surprising). But LLMs have indeed turned what was tedious
and expensive into something, if not trivial, at least relatively simple.

I do not claim to have become an expert on the subject, though: oh no. I tried to understand its basic principles, so that I
could at least spot when something looks odd. I will not claim that I checked everything, everywhere, myself. Instead, I tried
to put in place automated ways to check what this tool produces. More precisely, I have noticed that LLMs are really at their
best when you help them to "close the loop", that is, when they can check and judge their own results themselves, and iterate on
them again and again. I applied that principle here, and the result seems plausible.

I am not the only one to have had the idea for this application, by the way. After my misadventure, I wanted to see whether
there were other, unofficial maps that could have warned me. There were indeed one or two, but nothing really useful or
reliable. Today, the same search brings up many new sites that offer more or less the same thing as this repo. Most of them are
commercial, or at least have a commercial idea at the back of their mind. Evidently, the people behind them think it is worth
the investment (if only to rent the infrastructure of the front end). I tend to think that they are miscalculating: AI has
dramatically raised the threshold above which something can be monetised, and that threshold is moving higher and higher, faster
and faster. The mere existence of this repo is further evidence of that. Anyone with basic knowledge can generate their own
custom map, and if you do not agree with my choices, well, ask Claude to clone or even fork the repo, and to make the changes
you want. Why should you have to *put up with* choices made by others, and *pay* for that on top of it, when you could simply
*generate* your own?

What does this mean for the future? Hard to say! As we have seen, the *implementation* (i.e. the code) is now becoming much
cheaper, so it is reasonable to imagine that the "value" will shift, not so much to the method (an isolated individual, helped
by AI, will always be able to build convincing physical models) as to the data, their quality and their quantity. That is why an
initiative like [adsb.lol](https://www.adsb.lol) is truly of public benefit (thanks, guys).

I imagine that the industry, which until recently held monopolies on data and expertise, is not so happy to lose them one by
one. How could it react? Some data must be disclosed by law. There, short of intense lobbying (which is a real risk!), the
sector will have to comply.

But the way it complies may change. In Germany, for example, [the law](https://www.gesetze-im-internet.de/luftvg/__19a.html)
does require the noise measured around airports to be published regularly, but nothing in it seems to oblige the airports to
offer a portal with time-stamped data, fine enough to be interesting: a simple monthly PDF of aggregated figures might do. And
yet some airports do offer one, [Frankfurt](https://franom.fraport.de/franom.php?lang=en) for example, probably as a sign of
goodwill and transparency. In practice, that avalanche of data is hard to use without the proper tools, which are not provided,
so publishing it is fairly harmless for them. But what if any random guy can now make those figures talk, with the help of AI?
The data suddenly become a liability, and I would not be surprised if those who hold them became less inclined to open them.

Unless citizens keep their eyes open, and make sure that enough data, of good quality, keep being published ;)
