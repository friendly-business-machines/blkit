# Build the BLKit user guide

From the repository root, install Zensical with `uv tool install zensical==0.1.8`
or use `uvx --from zensical==0.1.8 zensical` in place of `zensical`.
Preview with `zensical serve`. The generated site stays in the ignored
`site/` directory.

```sh
zensical build --clean --strict
python3 tools/check-user-docs.py --test
python3 tools/check-user-docs.py
```

The first TOML, BL and JSON fences in each runnable guide define the project, source and verification cases. Use a different language label for illustrative fragments. The project tests isolate package names and run the published programs before and after each exercise.

```sh
python3 tools/cargo-test.py test -p blkit-cli --test project user_guides:: -- --test-threads=1
```

Append a case name to the filter to test one example, such as `user_guides::invoice`.
