# Add project specific ProGuard rules here.
# You can control the set of applied configuration files using the
# proguardFiles setting in build.gradle.
#
# For more details, see
#   http://developer.android.com/guide/developing/tools/proguard.html

# If your project uses WebView with JS, uncomment the following
# and specify the fully qualified class name to the JavaScript interface
# class:
#-keepclassmembers class fqcn.of.javascript.interface.for.webview {
#   public *;
#}

# Uncomment this to preserve the line number information for
# debugging stack traces.
#-keepattributes SourceFile,LineNumberTable

# If you keep the line number information, uncomment this to
# hide the original source file name.
#-renamesourcefileattribute SourceFile

# ComponentDiscovery (ML Kit's MlKitInitProvider) creates each registrar named in the manifest's meta-data by its
# no-argument constructor. firebase-components' own rule keeps these classes with no member list, and R8 full mode
# then removes the constructors ("Could not instantiate … NoSuchMethodException <init>" at every launch).
# ci/github/android-registrar-check.py checks the release APK for it.
-keep class * implements com.google.firebase.components.ComponentRegistrar { <init>(); }
