# Check YouTube Data API video metadata

Supply a nonempty title of at most 100 characters and remove literal `<` and `>` from both the title and description. Use 5,000 UTF-8 bytes as the description budget because YouTube's published limits disagree. Count the entire tag list before dropping any entries. [Video fields](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video) · [Upload requirements](https://developers.google.com/youtube/terms/required-minimum-functionality#uploading_videos)

## Update an existing snippet

Read the current snippet with `videos.list` using `part=snippet&id=VIDEO_ID`. For `videos.update`, set `part=snippet` and send the video's `id`, `snippet.title` and `snippet.categoryId` in the JSON body. Carry forward `snippet.description` and `snippet.tags` if you want to keep them. YouTube clears either one you omit. Include `snippet.defaultAudioLanguage` to keep it from resetting to `en-US`. YouTube blocks title updates during an active Title Test & Compare experiment. [Read the snippet](https://developers.google.com/youtube/data/reference/rest/v3/videos/list) · [Update the snippet](https://developers.google.com/youtube/data/reference/rest/v3/videos/update)

## Title and description

Check the decoded JSON field values for `videos.insert` and `videos.update`. For example, `2 < 3` violates the rule even if JSON spells the angle bracket as `\u003C`. The title counting unit is unspecified. The required upload functionality sets the description limit at 5,000 **bytes**. The video resource and discovery schema set it at 5,000 **characters**. At 2,500 copies of `é` plus `a`, the description is 5,001 bytes and 2,501 Unicode scalars, so the two limits predict different results. The service boundary for such a request remains unresolved. [Video fields](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video) · [Upload requirements](https://developers.google.com/youtube/terms/required-minimum-functionality#uploading_videos) · [Discovery schema](https://youtube.googleapis.com/$discovery/rest?version=v3)

Both methods list HTTP 400 errors `invalidTitle`, `invalidDescription` and `invalidTags`. [API errors](https://developers.google.com/youtube/data/reference/rest/v3/errors)

## Tags

Submit `snippet.tags[]` as an array of strings and count against 500 characters. Add one per gap between entries and two per entry containing spaces. For example, `["night sky", "stars"]` costs 17. Five identical 99-character ASCII tags cost 499, and adding `x` as a sixth entry costs 501, even though duplicates and the single-letter tag would otherwise be eligible for removal. [Tag rules](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video)

Within the total limit, YouTube silently discards entries over 100 characters, single-character ASCII or Latin-1 entries such as `a` or `é`, and duplicates. The count unit for non-ASCII text and the comparison used for duplicates are unspecified. Compare the returned tags with the submitted list if you need to verify retention. [Video fields](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video)
