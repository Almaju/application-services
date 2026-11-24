# Ads Client

The Ads Client (MAC) is the library Firefox apps use to get ads from MARS and to tell MARS what the user did with them, without tracking the user.

## Language

### Parties

**MARS**:
The Mozilla Ads Routing Service: the server that picks the ads for each placement and receives their callbacks.
_Avoid_: ad server, backend, the API

**Environment**:
The MARS deployment requests go to: production, staging, or a custom URL.
_Avoid_: endpoint, server

### Asking for ads

**Placement**:
A named spot in an app where ads appear, identified by a placement ID that MARS knows.
_Avoid_: slot, zone, ad unit

**Placement request**:
A request for a given number of ads for one placement, optionally describing the content around it.
_Avoid_: ad config

**Ad request**:
One call to MARS carrying one or more placement requests, each placement at most once.
_Avoid_: ad call, fetch

**Fill**:
The ads MARS returns for a placement. A placement with no fill is left out of the result.

**IAB content**:
The categories of the page around a placement, in one version of the IAB Content Taxonomy.
_Avoid_: content category, context

**Block key**:
An opaque key MARS attaches to each ad, standing for its advertiser.

**Blocks**:
The block keys sent with an ad request so that MARS leaves out those advertisers' ads.
_Avoid_: blocklist, exclusions

**Context ID**:
A pseudonymous identifier sent with ad requests, rotated so MARS cannot follow one user over time.
_Avoid_: user ID, client ID, device ID

**OHTTP**:
Oblivious HTTP: sending a request through a relay so that MARS never sees the user's IP address.
_Avoid_: proxy

**Preflight**:
A direct request to MARS for the user's coarse geo-location and normalized user agent, which are then sent along with OHTTP requests that would otherwise lose them.

### Ads

**Ad**:
One creative MARS returns for a placement, together with its callbacks.
_Avoid_: creative, item

**Format**:
MARS's name for an ad's shape (billboard, leaderboard, rectangle, skyscraper, spoc or tile). It decides the ad's kind.

**Ad kind**:
Whether an ad is an image ad, a spoc or a tile.
_Avoid_: ad type

**Image ad**:
An ad that is a single image in one of the IAB display sizes: billboard, leaderboard, rectangle or skyscraper.
_Avoid_: display ad, banner

**Spoc**:
A sponsored content ad shaped like an article card, with a title, excerpt, domain and sponsor.
_Avoid_: sponsored story, native ad

**Tile**:
A sponsored shortcut, a name and an icon linking to the advertiser, shown among the user's top sites.
_Avoid_: sponsored top site, shortcut ad

**Frequency cap**:
A limit on how many impressions per day the spocs sharing one cap key may get.
_Avoid_: impression cap, capping rule

**Ranking**:
MARS's hints for ordering spocs in the app: a priority, an item score and personalization models.
_Avoid_: relevance

**Position**:
An ad's zero-based place within its placement's fill.
_Avoid_: index, rank, slot

### What the user did

**Callbacks**:
The URLs an ad carries for recording its impression and its clicks and, for some ads, a report.
_Avoid_: tracking URLs, pixels, beacons

**Impression**:
An ad having been shown to the user, recorded through its impression callback.
_Avoid_: view, display

**Click**:
The user opening an ad, recorded through its click callback.

**Report**:
The user telling Mozilla an ad is unwanted, with a report reason, sent through the ad's report callback. Impressions and clicks are _recorded_, never _reported_.
_Avoid_: flag, complaint, feedback

**Report reason**:
Why the user reported an ad: inappropriate, not interested, seen too many times, scam, misleading or offensive.
