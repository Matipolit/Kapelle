# R8's rules for a release build. kotlinx.serialization, Compose and Google Play services bring
# their own; what the app needs beyond them goes here.

# Stack traces in logs keep their line numbers; the names R8 gave are mapped back with the
# mapping file of the build (build/outputs/mapping/release/mapping.txt).
-keepattributes SourceFile,LineNumberTable
-renamesourcefileattribute SourceFile
